// Glass as a slab with a rounded bezel: rays from the eye are bent by Snell's
// law at the bezel, separately for red, green and blue.
struct Shape {
  rect: vec4f,   // centre.xy, half-size.xy, in pixels
  param: vec4f,  // radius, frost, opacity, shadow
  fill: vec4f,   // a plain colour instead of glass when w is 1
}
struct Globals {
  size: vec2f, light: vec2f,
  merge: f32, bezel: f32, thickness: f32, tint: f32,
  accent: vec4f,
  saturation: f32, opaque_mode: f32, count: u32, pad: u32,
  shapes: array<Shape, 32>,
}
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var scene: texture_2d<f32>;
@group(0) @binding(3) var blurred: texture_2d<f32>;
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
  return mix(textureSampleLevel(scene, samp, uv, 0.0).rgb,
             textureSampleLevel(blurred, samp, uv, 0.0).rgb, frost);
}
fn luma(c: vec3f) -> f32 { return dot(c, vec3f(0.2126, 0.7152, 0.0722)); }

// One brightness per panel, so its text never changes colour half-way.
fn panel_light(s: Shape) -> f32 {
  var sum = 0.0;
  for (var i = 0; i < 5; i++) {
    let o = vec2f((f32(i) - 2.0) * 0.4, (f32(i % 2) - 0.5) * 0.8) * s.rect.zw;
    let uv = clamp((s.rect.xy + o) / g.size, vec2f(0.0), vec2f(1.0));
    sum += luma(textureSampleLevel(blurred, samp, uv, 3.0).rgb);
  }
  return sum / 5.0;
}

@fragment fn fs(in: Vary) -> @location(0) vec4f {
  let p = in.uv * g.size;
  if (g.count == 0u) { discard; }
  let f = field(p);
  if (f.d > 48.0) { discard; }
  let s = g.shapes[f.nearest];

  let shadow = 0.22 * s.param.w * s.param.z * exp(-max(field(p - vec2f(0.0, 6.0)).d, 0.0) / 11.0);
  let cover = clamp(0.5 - f.d, 0.0, 1.0) * s.param.z;
  if (cover <= 0.0) { return vec4f(0.0, 0.0, 0.0, shadow); }

  let o = textureLoad(overlay, vec2i(p), 0);
  let on_accent = select(vec3f(0.08, 0.08, 0.10), vec3f(1.0), luma(g.accent.rgb) < 0.45);
  if (s.fill.w > 0.5) {
    var c = s.fill.rgb;
    let ink = select(vec3f(0.95), vec3f(0.10, 0.10, 0.12), luma(c) > 0.45);
    c = mix(c, ink, o.b * 0.12);
    c = mix(c, g.accent.rgb, o.g);
    c = mix(c, mix(ink, on_accent, o.g), o.r);
    return vec4f(c * cover, cover + shadow * (1.0 - cover));
  }

  let grad = vec2f(field(p + vec2f(1.0, 0.0)).d - field(p - vec2f(1.0, 0.0)).d,
                   field(p + vec2f(0.0, 1.0)).d - field(p - vec2f(0.0, 1.0)).d);
  let n = select(vec2f(0.0), normalize(grad + vec2f(1e-6)), length(grad) > 1e-3);

  // Squircle bezel: h(t) = (1 - (1-t)^4)^(1/4), t = 0 at the rim.
  let u = 1.0 - clamp(-f.d / g.bezel, 0.0, 1.0);
  let h = pow(max(1.0 - u * u * u * u, 1e-3), 0.25);
  let slope = min(u * u / (h * h * h), 5.0) * g.thickness * 0.5 / g.bezel;
  let normal = normalize(vec3f(n * slope, 1.0));
  let ior = array<f32, 3>(1.46, 1.50, 1.55);
  var c = vec3f(0.0);
  for (var i = 0; i < 3; i++) {
    let ray = refract(vec3f(0.0, 0.0, -1.0), normal, 1.0 / ior[i]);
    let q = p + ray.xy / max(-ray.z, 0.2) * g.thickness * (0.6 + h);
    c[i] = behind(q, s.param.y)[i];
  }

  let light = panel_light(s);
  let bright = smoothstep(0.44, 0.48, light);
  // Mid-tones suit neither dark nor light text, so the glass itself leans to one side.
  let lean = 0.38 * (1.0 - smoothstep(0.0, 0.32, abs(light - 0.46)));
  let base = mix(vec3f(0.09, 0.09, 0.11), vec3f(1.0), bright);
  c = mix(vec3f(luma(c)), c, g.saturation);
  c = mix(c, base, min(g.tint + lean + 0.42 * s.param.y * s.param.y, 0.85));
  c = mix(c, base, g.opaque_mode * 0.92);

  // Rim: bright facing the light, with a dimmer glint opposite.
  let l = normalize(g.light - p + vec2f(1e-3));
  let facing = dot(n, l);
  let rim = 1.0 - smoothstep(0.4, 2.2, abs(f.d + 1.0));
  c += rim * (0.14 + 0.55 * pow(max(facing, 0.0), 3.0) + 0.28 * pow(max(-facing, 0.0), 3.0));
  c += 0.08 * u * u * max(facing, 0.0);
  c += 0.06 * exp(-length(g.light - p) / 90.0);

  // Overlay channels: r = text and icons, g = accent, b = soft highlight.
  let ink = mix(vec3f(1.0), vec3f(0.05, 0.05, 0.07), bright);
  c = mix(c, ink, o.b * 0.14);
  c = mix(c, g.accent.rgb, o.g);
  // Red and green together mark text that sits on the accent colour.
  c = mix(c, mix(ink, on_accent, o.g), o.r);
  return vec4f(clamp(c, vec3f(0.0), vec3f(1.0)) * cover, cover + shadow * (1.0 - cover));
}
