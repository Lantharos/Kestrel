const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

fn kawase_up(image: texture_2d<f32>, smoother: sampler, uv: vec2<f32>, t: vec2<f32>) -> vec4<f32> {
    var sum = textureSampleLevel(image, smoother, uv + vec2<f32>(-t.x * 2.0, 0.0), 0.0);
    sum += textureSampleLevel(image, smoother, uv + vec2<f32>(-t.x, t.y), 0.0) * 2.0;
    sum += textureSampleLevel(image, smoother, uv + vec2<f32>(0.0, t.y * 2.0), 0.0);
    sum += textureSampleLevel(image, smoother, uv + vec2<f32>(t.x, t.y), 0.0) * 2.0;
    sum += textureSampleLevel(image, smoother, uv + vec2<f32>(t.x * 2.0, 0.0), 0.0);
    sum += textureSampleLevel(image, smoother, uv + vec2<f32>(t.x, -t.y), 0.0) * 2.0;
    sum += textureSampleLevel(image, smoother, uv + vec2<f32>(0.0, -t.y * 2.0), 0.0);
    sum += textureSampleLevel(image, smoother, uv + vec2<f32>(-t.x, -t.y), 0.0) * 2.0;
    return sum / 12.0;
}

fn shaded(color: vec4<f32>, dim: f32, lift: f32, saturation: f32) -> vec4<f32> {
    let luma = dot(color.rgb, LUMA) / max(color.a, 0.001);
    let dimmed = color.rgb * (1.0 - dim * smoothstep(0.3, 0.95, luma));
    let lifted = mix(dimmed, vec3<f32>(color.a), lift * (1.0 - smoothstep(0.1, 0.9, luma)));
    let grey = vec3<f32>(dot(lifted, LUMA));
    return vec4<f32>(clamp(mix(grey, lifted, saturation), vec3<f32>(0.0), vec3<f32>(color.a)), color.a);
}

fn unstretched(uv: vec2<f32>, stretch: f32) -> vec2<f32> {
    let held = vec2(step(0.0, stretch), 0.5);
    return held + (uv - held) / (1.0 + abs(stretch));
}
