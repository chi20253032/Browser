// Glass as iOS 26 draws it. The numbers come from pictures of it, see
// scripts/measure.py; tests/render.rs compares this with them.
struct Shape {
  rect: vec4f,   // centre.xy, half-size.xy, in pixels
  param: vec4f,  // radius, frost, opacity, shadow
  fill: vec4f,   // a plain colour instead of glass when w is 1, else x darkens the glass
}
struct Globals {
  size: vec2f, merge: f32, unit: f32, // unit: pixels per point
  bend: f32, bend_depth: f32, dark: f32, opaque_mode: f32,
  accent: vec3f, count: u32,
  shapes: array<Shape, 32>,
}
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var small: texture_2d<f32>;
@group(0) @binding(3) var large: texture_2d<f32>;
@group(0) @binding(4) var overlay: texture_2d<f32>;

struct Vary { @builtin(position) pos: vec4f, @location(0) uv: vec2f }

@vertex fn vs(@builtin(vertex_index) i: u32) -> Vary {
  let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
  return Vary(vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0), p);
}

struct Field { d: f32, nearest: u32 }

fn box(p: vec2f, s: Shape) -> f32 {
  let q = abs(p - s.rect.xy) - s.rect.zw + s.param.x;
  return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - s.param.x;
}
fn field(p: vec2f) -> Field {
  var f = Field(1e5, 0u);
  var best = 1e5;
  for (var i = 0u; i < g.count; i++) {
    let d = box(p, g.shapes[i]);
    if (d < best) { best = d; f.nearest = i; }
    let h = max(g.merge - abs(f.d - d), 0.0) / g.merge;
    f.d = min(f.d, d) - h * h * g.merge * 0.25;
  }
  return f;
}
fn behind(px: vec2f, frost: f32) -> vec3f {
  let uv = clamp(px, vec2f(0.5), g.size - 0.5) / g.size;
  return mix(textureSampleLevel(small, samp, uv, 0.0).rgb,
             textureSampleLevel(large, samp, uv, 0.0).rgb, frost);
}
fn luma(c: vec3f) -> f32 { return dot(c, vec3f(0.2126, 0.7152, 0.0722)); }

// One brightness per panel, so its text never changes colour half-way.
fn panel_light(s: Shape) -> f32 {
  var sum = 0.0;
  for (var i = 0; i < 5; i++) {
    let o = vec2f((f32(i) - 2.0) * 0.4, (f32(i % 2) - 0.5) * 0.8) * s.rect.zw;
    let uv = clamp((s.rect.xy + o) / g.size, vec2f(0.0), vec2f(1.0));
    sum += luma(textureSampleLevel(large, samp, uv, 3.0).rgb);
  }
  return sum / 5.0;
}

// Red and blue together are print on paper, white where green joins them: a camera has to read it.
fn printed(base: vec3f, c: vec3f, o: vec4f) -> vec3f {
  if (min(o.g, min(o.r, o.b)) > 0.02) { return mix(base, vec3f(1.0), o.r); }
  return mix(c, vec3f(0.0), smoothstep(0.85, 0.95, min(o.r, o.b)));
}

@fragment fn fs(in: Vary) -> @location(0) vec4f {
  let p = in.uv * g.size;
  if (g.count == 0u) { discard; }
  let f = field(p);
  if (f.d > 60.0 * g.unit) { discard; }
  let s = g.shapes[f.nearest];

  let light = panel_light(s);
  let free = step(s.param.y, 0.5);
  let bright = mix(mix(1.0, smoothstep(0.20, 0.25, light), free), smoothstep(0.80, 0.85, light) * free, g.dark);
  let shadow = mix(0.075, 0.043, bright) * s.param.w * s.param.z
    * exp(-max(field(p - vec2f(0.0, 5.5 * g.unit)).d, 0.0) / (15.0 * g.unit));
  let cover = clamp(0.5 - f.d, 0.0, 1.0) * s.param.z;
  if (cover <= 0.0) { return vec4f(0.0, 0.0, 0.0, shadow); }

  let o = textureLoad(overlay, vec2i(p), 0);
  let on_accent = select(vec3f(0.08, 0.08, 0.10), vec3f(1.0), luma(g.accent) < 0.5);
  if (s.fill.w > 0.5) {
    var c = s.fill.rgb;
    let base = c;
    let ink = select(vec3f(0.95), vec3f(0.10, 0.10, 0.12), luma(c) > 0.45);
    c = mix(c, ink, o.b * 0.12);
    c = mix(c, g.accent, o.g);
    c = printed(base, mix(c, mix(ink, on_accent, o.g), o.r), o);
    return vec4f(c * cover, cover + shadow * (1.0 - cover));
  }

  let grad = vec2f(field(p + vec2f(1.0, 0.0)).d - field(p - vec2f(1.0, 0.0)).d,
                   field(p + vec2f(0.0, 1.0)).d - field(p - vec2f(0.0, 1.0)).d);
  let n = select(vec2f(0.0), normalize(grad + vec2f(1e-6)), length(grad) > 1e-3);

  // The rim shows what lies further in.
  var c = behind(p - n * g.bend * exp(f.d / g.bend_depth), s.param.y);

  // Brightness follows a curve of its own; colours keep part of their strength.
  let l = luma(c);
  let curve = vec3f(1.0, l, l * l);
  let white = mix(vec4f(0.504, 0.764, -0.274, 0.47), vec4f(0.696, 0.368, -0.085, 0.72), s.param.y);
  let black = mix(vec4f(0.055, 0.642, -0.218, 0.60), vec4f(0.064, 0.377, -0.074, 0.70), s.param.y);
  let k = mix(black, white, bright);
  c = vec3f(dot(k.xyz, curve)) + (c - l) * k.w;
  c = mix(c, mix(vec3f(0.11), vec3f(0.98), bright), g.opaque_mode * 0.92);
  c *= 1.0 - s.fill.x;
  c += 0.16 * (1.0 - smoothstep(0.7, 1.2, -f.d / g.unit));

  // Overlay channels: r = text and icons, g = accent, b = soft highlight.
  let base = c;
  let ink = mix(vec3f(1.0), vec3f(0.05, 0.05, 0.07), bright);
  c = mix(c, ink, o.b * 0.14);
  c = mix(c, g.accent, o.g);
  // Red and green together mark text that sits on the accent colour.
  c = printed(base, mix(c, mix(ink, on_accent, o.g), o.r), o);
  return vec4f(clamp(c, vec3f(0.0), vec3f(1.0)) * cover, cover + shadow * (1.0 - cover));
}
