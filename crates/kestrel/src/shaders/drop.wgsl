fn melt(a: Outline, b: Outline, softness: f32) -> Outline {
    let h = clamp(0.5 + 0.5 * (b.distance - a.distance) / softness, 0.0, 1.0);
    let distance = mix(b.distance, a.distance, h) - softness * h * (1.0 - h);
    return Outline(distance, mix(b.normal, a.normal, h));
}

fn bulb(p: vec2<f32>, radius: f32) -> Outline {
    let d = length(p);
    return Outline(d - radius, p / max(d, 0.001));
}

struct GlassEdge {
    shape: Outline,
    local: vec2<f32>,
    half_size: vec2<f32>,
    radius: f32,
    bead: f32,
    curve: f32,
}

fn raised_edge(x: f32, y: f32, bridge: vec4<f32>, axis: vec2<f32>, tangent: vec2<f32>, scale: f32) -> Outline {
    let progress = abs(bridge.w);
    let pull = smoothstep(0.02, 0.32, progress) * (1.0 - smoothstep(0.53, 0.89, progress));
    let lift = min(bridge.z * 0.48, 4.0 * scale) * pull;
    let u = x / bridge.y;
    let shoulder = max(0.0, 1.0 - u * u);
    let slope = 4.0 * lift * u * shoulder / bridge.y;
    return Outline(bridge.z - y - lift * shoulder * shoulder, normalize(slope * tangent - axis));
}

fn point_drop(plain: GlassEdge, bridge: vec4<f32>, axis: vec2<f32>, tangent: vec2<f32>,
              x: f32, y: f32, tip: f32, scale: f32) -> GlassEdge {
    let width = bridge.y;
    let depth = bridge.z;
    let progress = abs(bridge.w);
    let pull = smoothstep(0.40, 0.88, progress);
    let size = min(width * 0.48, depth * 0.46);
    let nose = min(size * 0.26, 3.0 * scale);
    let start = vec2<f32>(0.0, -size * 0.46);
    let end = vec2<f32>((2.0 * tip - 1.0) * max(0.0, width - nose), depth - nose);
    let line = end - start;
    let delta = vec2<f32>(x, y) - start;
    let t = clamp(dot(delta, line) / max(dot(line, line), 0.001), 0.0, 1.0 - pull);
    let offset = delta - line * t;
    let local = tangent * offset.x + axis * offset.y;
    let radius = mix(size, nose, t * (2.0 - t)) * (1.0 - pull);
    let joint = max(0.01, size * 0.86 * (1.0 - pull));
    let stem = bulb(local, radius);
    var shape = melt(plain.shape, stem, joint);
    shape.normal /= max(length(shape.normal), 0.001);
    let body = smoothstep(-joint, joint, y) * (1.0 - pull);
    let span = max(scale, radius);
    return GlassEdge(shape, mix(plain.local, local, body), mix(plain.half_size, vec2<f32>(span), body),
        mix(plain.radius, span * 0.95, body), 0.0, body);
}

fn glass_edge(position: vec2<f32>, slab: vec4<f32>, corner: f32, round: f32,
              bridge: vec4<f32>, axis: vec2<f32>, scale: f32, tip: f32) -> GlassEdge {
    let depth = bridge.z;
    let half_size = (slab.zw - abs(axis) * depth) * 0.5;
    let origin = slab.xy + max(-axis, vec2<f32>(0.0)) * depth;
    let p = position - origin - half_size;
    let edge = outline(p, half_size, corner, round);
    let plain = GlassEdge(edge, p, half_size, corner, 0.0, 0.0);
    if depth == 0.0 {
        return plain;
    }
    let tangent = abs(axis.yx);
    let width = bridge.y;
    let progress = bridge.w;
    let x = dot(position, tangent) - bridge.x;
    let y = dot(p, axis) - dot(half_size, abs(axis));
    if abs(x) > width || y < -width {
        return plain;
    }
    if tip >= 0.0 {
        return point_drop(plain, bridge, axis, tangent, x, y, tip, scale);
    }
    let base = raised_edge(x, y, bridge, axis, tangent, scale);
    let phase = abs(progress);
    let pinch = smoothstep(0.18, 0.64, phase);
    let join = max(0.01, min(width * 0.28, depth * 0.48) * (1.0 - pinch));
    let bead_size = smoothstep(0.15, 0.48, depth / width);
    let radius = mix(-scale, min(width, depth) * 0.27, bead_size);
    let bend = min(width * 0.18, depth * 0.42) * (1.0 - pinch);
    let v = clamp(2.0 * y / depth - 1.0, -1.0, 1.0);
    let slope = -4.0 * bend * v / depth;
    let normal = tangent * sign(x) + axis * slope;
    let distance = abs(x) - width * (0.40 - pinch * 0.74) - bend * v * v;
    let unit = inverseSqrt(1.0 + slope * slope);
    let neck = Outline(distance * unit, normal * unit);
    let cap = -y - 0.55 * join;
    let stem = Outline(max(cap, neck.distance), select(neck.normal, -axis, cap > neck.distance));
    let fall = smoothstep(0.48, 0.88, phase);
    let center = depth * (0.45 + select(0.95, -0.95, progress < 0.0) * fall * fall);
    let stretch = 1.0 + fall * (0.6 - 0.9 * fall);
    let local = tangent * x * stretch + axis * (y - center) / stretch;
    var bead = bulb(local, radius);
    bead.normal *= tangent * stretch + abs(axis) / stretch;
    let drop = melt(stem, bead, max(0.01, radius * 0.85));
    var shape = melt(edge, melt(drop, base, join), join);
    shape.normal /= max(length(shape.normal), 0.001);
    let body = smoothstep(-join, join, y) * (1.0 - smoothstep(0.75 * width, width, abs(x)));
    let separation = smoothstep(0.48, 0.66, phase);
    let lens = separation * (1.0 - smoothstep(0.0, max(0.01, radius * 0.5), bead.distance));
    let span = max(scale, mix(width * 0.5, radius, separation));
    return GlassEdge(shape, mix(p, local, body), mix(half_size, vec2<f32>(span), body),
        mix(corner, span * 0.95, body), lens, body);
}
