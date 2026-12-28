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
    shown: f32,
}

struct Base {
    axis: vec2<f32>,
    before: f32,
    after: f32,
    thickness: f32,
    radius: f32,
    round: f32,
}

// The side the drop leaves the pane from, and how the surface it hangs on
// ends: how far its edge runs either way, how thick it is and its corners.
fn unpack_base(packed: vec2<u32>) -> Base {
    let side = packed.y & 3u;
    let along = select(-1.0, 1.0, side == 1u || side == 2u);
    let axis = select(vec2<f32>(0.0, along), vec2<f32>(along, 0.0), side == 1u || side == 3u);
    return Base(
        axis,
        f32(packed.x & 0xffffu) / 8.0,
        f32(packed.x >> 16u) / 8.0,
        f32((packed.y >> 3u) & 0x1fffu) / 4.0,
        f32(packed.y >> 16u) / 16.0,
        f32((packed.y >> 2u) & 1u),
    );
}

// The edge of the surface the drop hangs on, corners included.
fn base_edge(x: f32, rise: f32, base: Base, tangent: vec2<f32>) -> Outline {
    let half_size = vec2<f32>(base.before + base.after, base.thickness) * 0.5;
    let p = vec2<f32>(x - (base.after - base.before) * 0.5, rise - half_size.y);
    let edge = outline(p, half_size, base.radius, base.round);
    return Outline(edge.distance, tangent * edge.normal.x + base.axis * edge.normal.y);
}

// Where along the edge the neck lands and how wide it may be there, so that it
// meets the edge before its corners turn away.
fn landed(base: Base, full: f32) -> vec2<f32> {
    let corner = base.radius * 0.6;
    let wide = clamp((base.before + base.after) * 0.5 - corner, 0.01, full);
    let first = corner + wide - base.before;
    return vec2<f32>(clamp(0.0, first, max(first, base.after - corner - wide)), wide);
}

fn point_drop(plain: GlassEdge, bridge: vec4<f32>, axis: vec2<f32>, tangent: vec2<f32>,
              x: f32, y: f32, tip: f32, scale: f32) -> GlassEdge {
    let width = bridge.y;
    let depth = bridge.z;
    let progress = bridge.w;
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
        mix(plain.radius, span * 0.95, body), body, 1.0);
}

// How far the drop covers the edge it hangs on, so that no line crosses it.
const EDGE: f32 = 2.0;

fn glass_edge(position: vec2<f32>, slab: vec4<f32>, corner: f32, round: f32,
              bridge: vec4<f32>, packed: vec2<u32>, scale: f32, tip: f32) -> GlassEdge {
    let base = unpack_base(packed);
    let axis = base.axis;
    let reach = bridge.z;
    let half_size = (slab.zw - abs(axis) * reach) * 0.5;
    let origin = slab.xy + max(-axis, vec2<f32>(0.0)) * reach;
    let p = position - origin - half_size;
    let edge = outline(p, half_size, corner, round);
    let plain = GlassEdge(edge, p, half_size, corner, 0.0, 1.0);
    if reach == 0.0 {
        return plain;
    }
    let tangent = abs(axis.yx);
    let width = bridge.y;
    let x = dot(position, tangent) - bridge.x;
    let y = dot(p, axis) - dot(half_size, abs(axis));
    if abs(x) > width || y < -width {
        return plain;
    }
    if tip >= 0.0 {
        return point_drop(plain, bridge, axis, tangent, x, y, tip, scale);
    }
    let depth = max(reach + tip + 1.0, 0.01);
    let foot = base_edge(x, y - depth, base, tangent);
    let pinch = smoothstep(0.16, 0.86, bridge.w);
    let join = max(0.01, min(width * 0.28, depth * 0.48));
    let bend = min(width * 0.12, depth * 0.28);
    let v = clamp(2.0 * y / depth - 1.0, -1.0, 1.0);
    let full = width * 0.42;
    let landing = landed(base, full);
    let along = clamp(y / depth, 0.0, 1.0);
    let swing = along * along * (3.0 - 2.0 * along);
    let turn = 6.0 * along * (1.0 - along) / depth;
    let off = x - landing.x * swing;
    let narrowed = full - landing.y;
    let slope = narrowed * turn - 4.0 * bend * v / depth - sign(off) * landing.x * turn;
    let unit = inverseSqrt(1.0 + slope * slope);
    let neck = mix(full - bend, -join - bend, pinch) + bend * v * v - narrowed * swing;
    let stem = Outline((abs(off) - neck) * unit, (tangent * sign(off) + axis * slope) * unit);
    var shape = melt(edge, melt(stem, foot, join), join);
    shape.normal /= max(length(shape.normal), 0.001);
    let body = smoothstep(-join, join, y) * (1.0 - smoothstep(0.75 * width, width, abs(x)));
    let raised = clamp((foot.distance - shape.distance) / scale, 0.0, 1.0);
    let own = raised * clamp(foot.distance / scale + EDGE, 0.0, 1.0);
    let span = max(scale, width * 0.5);
    let local = tangent * x + axis * (y - depth * 0.5);
    return GlassEdge(shape, mix(p, local, body), mix(half_size, vec2<f32>(span), body),
        mix(corner, span * 0.95, body), 0.0, own);
}
