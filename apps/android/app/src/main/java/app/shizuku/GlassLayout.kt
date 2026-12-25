package app.shizuku

import android.content.Context
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RenderEffect
import android.graphics.RenderNode
import android.graphics.RuntimeShader
import android.graphics.Shader
import android.os.Build
import android.view.MotionEvent
import android.view.View
import android.widget.FrameLayout
import android.annotation.TargetApi

/**
 * Child 0 is the page; every other child marked with [glass] is drawn on a
 * panel that refracts it. Android 13+ runs the lens shader, Android 12 blurs
 * only, and older versions get a plain translucent panel.
 */
class GlassLayout(context: Context) : FrameLayout(context) {
    class Glass(val radiusDp: Float, val frost: Float)

    var opaque = false
        set(value) { field = value; invalidate() }

    private val density = resources.displayMetrics.density
    private val page = RenderNode("page")
    private val lens = RenderNode("lens")
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG)
    private val shader: Any? = if (Build.VERSION.SDK_INT >= 33) RuntimeShader(LENS) else null
    private var lightX = 0f
    private var lightY = 0f

    val dark get() = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES

    init { setWillNotDraw(false) }

    fun glass(view: View, radiusDp: Float, frost: Float) = view.setTag(R_GLASS, Glass(radiusDp, frost))

    override fun dispatchTouchEvent(e: MotionEvent): Boolean {
        lightX = e.x; lightY = e.y
        return super.dispatchTouchEvent(e)
    }

    override fun dispatchDraw(canvas: Canvas) {
        val content = getChildAt(0) ?: return
        val panels = (1 until childCount).map(::getChildAt)
            .filter { it.visibility == VISIBLE && it.alpha > 0f && it.getTag(R_GLASS) != null }
        if (!canvas.isHardwareAccelerated || Build.VERSION.SDK_INT < 31 || opaque) {
            drawChild(canvas, content, drawingTime)
            panels.forEach { drawFlat(canvas, it) }
        } else {
            page.setPosition(0, 0, width, height)
            val record = page.beginRecording()
            drawChild(record, content, drawingTime)
            page.endRecording()
            canvas.drawRenderNode(page)
            if (panels.isNotEmpty()) drawLens(canvas, panels)
        }
        for (i in 1 until childCount) getChildAt(i).let { if (it.visibility == VISIBLE) drawChild(canvas, it, drawingTime) }
        // The page may repaint by itself, which must refresh the glass over it too.
        if (panels.isNotEmpty() && Build.VERSION.SDK_INT >= 31 && !opaque) postInvalidateOnAnimation()
    }

    @TargetApi(31)
    private fun drawLens(canvas: Canvas, panels: List<View>) {
        // Panels with the same frost share one pass, so that they can flow together.
        for ((frost, group) in panels.take(MAX * 2).groupBy { (it.getTag(R_GLASS) as Glass).frost }) {
            val blur = (2f + 22f * frost * frost) * density
            val soft = RenderEffect.createBlurEffect(blur, blur, Shader.TileMode.CLAMP)
            lens.setPosition(0, 0, width, height)
            val record = lens.beginRecording()
            record.drawRenderNode(page)
            lens.endRecording()
            if (Build.VERSION.SDK_INT >= 33) {
                lens.setRenderEffect(lensEffect(group.take(MAX), frost, soft))
                canvas.drawRenderNode(lens)
            } else {
                lens.setRenderEffect(soft)
                for (v in group) {
                    canvas.save()
                    canvas.clipPath(android.graphics.Path().apply {
                        val r = radius(v)
                        addRoundRect(v.x, v.y, v.x + v.width, v.y + v.height, r, r, android.graphics.Path.Direction.CW)
                    })
                    canvas.drawRenderNode(lens)
                    canvas.restore()
                    drawFlat(canvas, v, 90)
                }
            }
        }
    }

    @TargetApi(33)
    private fun lensEffect(group: List<View>, frost: Float, soft: RenderEffect): RenderEffect {
        val t = Core.tokens
        fun token(name: String) = t.getDouble(name).toFloat()
        val rects = FloatArray(MAX * 4)
        val params = FloatArray(MAX * 2)
        group.forEachIndexed { i, v ->
            val hw = v.width * v.scaleX / 2; val hh = v.height * v.scaleY / 2
            rects[i * 4] = v.x + v.width / 2f; rects[i * 4 + 1] = v.y + v.height / 2f
            rects[i * 4 + 2] = hw; rects[i * 4 + 3] = hh
            params[i * 2] = minOf(radius(v), hw, hh); params[i * 2 + 1] = v.alpha
        }
        val s = shader as RuntimeShader
        s.setFloatUniform("size", width.toFloat(), height.toFloat())
        s.setFloatUniform("light", lightX, lightY)
        s.setFloatUniform("merge", token("merge") * density)
        s.setFloatUniform("bezel", token("bezel") * density)
        s.setFloatUniform("thickness", token("thickness") * density)
        s.setFloatUniform("tint", token("tint") + 0.42f * frost * frost)
        s.setFloatUniform("saturation", token("saturation"))
        s.setFloatUniform("unit", density)
        s.setFloatUniform("base", if (dark) floatArrayOf(0.09f, 0.09f, 0.11f) else floatArrayOf(1f, 1f, 1f))
        s.setIntUniform("count", group.size)
        s.setFloatUniform("rects", rects)
        s.setFloatUniform("params", params)
        return RenderEffect.createChainEffect(RenderEffect.createRuntimeShaderEffect(s, "content"), soft)
    }

    private fun radius(v: View) = (v.getTag(R_GLASS) as Glass).radiusDp * density

    private fun drawFlat(canvas: Canvas, v: View, alpha: Int = if (opaque) 250 else 225) {
        val c = if (dark) 28 else 250
        fill.color = Color.argb((alpha * v.alpha).toInt(), c, c, c)
        canvas.drawRoundRect(v.x, v.y, v.x + v.width, v.y + v.height, radius(v), radius(v), fill)
    }

    private companion object {
        const val MAX = 8
        val R_GLASS = android.R.id.background

        // The same optics as crates/glass/src/glass.wgsl.
        const val LENS = """
uniform shader content;
uniform float2 size;
uniform float2 light;
uniform float merge; uniform float bezel; uniform float thickness;
uniform float tint; uniform float saturation; uniform float unit;
uniform float3 base;
uniform int count;
uniform float4 rects[8];
uniform float2 params[8];

float box(float2 p, float4 r, float radius) {
  float2 q = abs(p - r.xy) - r.zw + radius;
  return length(max(q, float2(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}
// x: distance, y: opacity of the nearest panel
float2 field(float2 p) {
  float d = 1e5; float best = 1e5; float opacity = 0.0;
  for (int i = 0; i < 8; i++) {
    if (i < count) {
      float b = box(p, rects[i], params[i].x);
      if (b < best) { best = b; opacity = params[i].y; }
      float h = max(merge - abs(d - b), 0.0) / merge;
      d = min(d, b) - h * h * merge * 0.25;
    }
  }
  return float2(d, opacity);
}
half4 main(float2 p) {
  float2 f = field(p);
  float d = f.x;
  if (d > 40.0 * unit) return half4(0.0);
  float shadow = 0.18 * f.y * exp(-max(field(p - float2(0.0, 5.0 * unit)).x, 0.0) / (9.0 * unit));
  float cover = clamp(0.5 - d, 0.0, 1.0) * f.y;
  if (cover <= 0.0) return half4(0.0, 0.0, 0.0, shadow);
  float2 g = float2(field(p + float2(1.0, 0.0)).x - field(p - float2(1.0, 0.0)).x,
                    field(p + float2(0.0, 1.0)).x - field(p - float2(0.0, 1.0)).x);
  float2 n = length(g) > 1e-3 ? normalize(g) : float2(0.0);
  float u = 1.0 - clamp(-d / bezel, 0.0, 1.0);
  float h = pow(max(1.0 - u * u * u * u, 1e-3), 0.25);
  float slope = min(u * u / (h * h * h), 5.0) * thickness * 0.5 / bezel;
  float3 normal = normalize(float3(n * slope, 1.0));
  float3 c;
  float2 lo = float2(0.5); float2 hi = size - 0.5;
  float3 r = refract(float3(0.0, 0.0, -1.0), normal, 1.0 / 1.46);
  c.r = content.eval(clamp(p + r.xy / max(-r.z, 0.2) * thickness * (0.6 + h), lo, hi)).r;
  r = refract(float3(0.0, 0.0, -1.0), normal, 1.0 / 1.50);
  c.g = content.eval(clamp(p + r.xy / max(-r.z, 0.2) * thickness * (0.6 + h), lo, hi)).g;
  r = refract(float3(0.0, 0.0, -1.0), normal, 1.0 / 1.55);
  c.b = content.eval(clamp(p + r.xy / max(-r.z, 0.2) * thickness * (0.6 + h), lo, hi)).b;
  float grey = dot(c, float3(0.2126, 0.7152, 0.0722));
  c = mix(mix(float3(grey), c, saturation), base, clamp(tint + 0.25, 0.0, 0.9));
  float facing = dot(n, normalize(light - p + float2(0.001)));
  float rim = 1.0 - smoothstep(0.4 * unit, 1.6 * unit, abs(d + unit));
  c += rim * (0.14 + 0.55 * pow(max(facing, 0.0), 3.0) + 0.28 * pow(max(-facing, 0.0), 3.0));
  c += 0.05 * exp(-length(light - p) / (90.0 * unit));
  return half4(half3(clamp(c, 0.0, 1.0) * cover), cover + shadow * (1.0 - cover));
}
"""
    }
}
