package app.shizuku

import android.view.animation.Interpolator
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.ln
import kotlin.math.sin
import kotlin.math.sqrt

/** A damped spring from design/tokens.json, so that everything moves as measured on iOS. */
class Spring(name: String) : Interpolator {
    private val pull = sqrt(Core.tokens.getDouble("${name}Stiffness"))
    private val fade = Core.tokens.getDouble("${name}Damping") / 2
    private val turn = sqrt((pull * pull - fade * fade).coerceAtLeast(1.0))
    private val seconds = ln(300.0) / fade
    val duration = (seconds * 1000).toLong()

    override fun getInterpolation(part: Float): Float {
        if (part >= 1f) return 1f
        val t = part * seconds
        return (1 - exp(-fade * t) * (cos(turn * t) + fade / turn * sin(turn * t))).toFloat()
    }
}
