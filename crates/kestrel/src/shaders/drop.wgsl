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

fn returning(plain: GlassEdge, bridge: vec4<f32>, axis: vec2<f32>, tangent: vec2<f32>, x: f32, y: f32) -> GlassEdge {
    let width = bridge.y;
    let depth = bridge.z;
    let tip = depth * 1.25 * (1.0 - smoothstep(0.4, 0.9, -bridge.w));
    let radius = min(width * 0.44, tip * 0.58);
    let center = tip - radius;
    let shaft = tangent * x + axis * (y - clamp(y, 0.0, center));
    let local = tangent * x + axis * (y - center);
    let joint = max(0.01, radius * 0.74);
    let drop = melt(bulb(shaft, radius * 0.73), bulb(local, radius), joint);
    let base = melt(drop, Outline(depth - y, -axis), joint);
    var shape = melt(plain.shape, base, joint);
    shape.normal /= max(length(shape.normal), 0.001);
    let body = smoothstep(-joint, joint, y) * (1.0 - smoothstep(0.75 * width, width, abs(x)));
    let span = max(1.0, radius);
    return GlassEdge(shape, mix(plain.local, local, body), mix(plain.half_size, vec2<f32>(span), body),
        mix(plain.radius, span * 0.95, body), 0.0, body);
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
    if progress < 0.0 {
        return returning(plain, bridge, axis, tangent, x, y);
    }
    let size = width * 0.5 * (1.0 - smoothstep(0.39, 0.74, progress));
    let softness = max(scale, size);
    let retreat = width * 0.2 * smoothstep(0.63, 0.78, progress);
    let head = bulb(tangent * x + axis * (y - size * 0.32), size - retreat);
    let foot = bulb(tangent * x + axis * (y - depth + size * 0.14), size * 0.77 - retreat);
    let neck = melt(head, foot, softness);
    let fall = smoothstep(0.58, 0.9, progress);
    let center = depth * (0.45 + fall * fall * 0.825);
    let stretch = 1.0 + fall * (0.6 - 0.9 * fall);
    let radius = min(width * 0.27, depth * 0.27);
    let local = tangent * x * stretch + axis * (y - center) / stretch;
    var bead = bulb(local, radius);
    bead.normal *= tangent * stretch + abs(axis) / stretch;
    let drop = melt(neck, bead, max(width * 0.22, softness));
    let join = max(softness * 0.8, width * 0.16);
    let anchor = Outline(depth - y, -axis);
    let base = melt(drop, anchor, join);
    var shape = melt(edge, base, join);
    shape.normal /= max(length(shape.normal), 0.001);
    let body = smoothstep(-join, join, y) * (1.0 - smoothstep(0.75 * width, width, abs(x)));
    let separation = smoothstep(0.50, 0.66, progress);
    let lens = separation * (1.0 - smoothstep(0.0, join, bead.distance));
    let span = mix(max(size, radius), radius, separation);
    return GlassEdge(shape, mix(p, local, body), mix(half_size, vec2<f32>(span), body),
        mix(corner, span * 0.95, body), lens, body);
}
