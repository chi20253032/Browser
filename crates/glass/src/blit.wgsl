struct Params { rect: vec4f, step: vec2f, pad: vec2f } // rect: x, y, w, h in 0..1
@group(0) @binding(0) var<uniform> u: Params;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var src: texture_2d<f32>;

struct Vary { @builtin(position) pos: vec4f, @location(0) uv: vec2f }

@vertex fn vs(@builtin(vertex_index) i: u32) -> Vary {
  let c = vec2f(f32(i & 1u), f32(i >> 1u));
  let p = u.rect.xy + c * u.rect.zw;
  return Vary(vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0), c);
}
@fragment fn copy(in: Vary) -> @location(0) vec4f {
  return vec4f(textureSampleLevel(src, samp, in.uv, 0.0).rgb, 1.0);
}
@fragment fn blur(in: Vary) -> @location(0) vec4f {
  let w = array<f32, 5>(0.227027, 0.194595, 0.121622, 0.054054, 0.016216);
  var c = textureSampleLevel(src, samp, in.uv, 0.0).rgb * w[0];
  for (var i = 1; i < 5; i++) {
    let o = u.step * f32(i);
    c += (textureSampleLevel(src, samp, in.uv + o, 0.0).rgb +
          textureSampleLevel(src, samp, in.uv - o, 0.0).rgb) * w[i];
  }
  return vec4f(c, 1.0);
}
