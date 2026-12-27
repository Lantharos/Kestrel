struct Draw {
    output: vec2<f32>,
    opacity: f32,
    ignore_alpha: f32,
    destination: vec4<f32>,
    source: vec4<f32>,
    shape: vec4<f32>,
    radius: f32,
    outline: f32,
    round: f32,
    turn: u32,
    spin: vec2<f32>,
    clip: vec2<f32>,
    see_through: vec2<f32>,
    dim: f32,
    black: f32,
    sample: vec4<f32>,
}

const OUTLINE: vec4<f32> = vec4<f32>(0.5, 0.5, 0.5, 0.3);

var<immediate> draw: Draw;

@group(0) @binding(0) var surface: texture_2d<f32>;
@group(0) @binding(1) var surface_sampler: sampler;
@group(0) @binding(2) var auxiliary: texture_2d<f32>;
@group(0) @binding(4) var tone: texture_2d<f32>;

const TONE_ENTRIES: f32 = 256.0;

struct SurfaceOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) background: vec3<f32>,
}

fn turned(point: vec2<f32>) -> vec2<f32> {
    switch draw.turn {
        case 1u: { return vec2<f32>(1.0 - point.y, point.x); }
        case 2u: { return 1.0 - point; }
        case 3u: { return vec2<f32>(point.y, 1.0 - point.x); }
        case 4u: { return vec2<f32>(1.0 - point.x, point.y); }
        case 5u: { return point.yx; }
        case 6u: { return vec2<f32>(point.x, 1.0 - point.y); }
        case 7u: { return 1.0 - point.yx; }
        default: { return point; }
    }
}

fn center() -> vec2<f32> {
    return draw.destination.xy + draw.destination.zw * 0.5;
}

fn spun(offset: vec2<f32>, spin: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(offset.x * spin.x - offset.y * spin.y, offset.x * spin.y + offset.y * spin.x);
}

fn clip_coverage(position: vec2<f32>) -> f32 {
    if draw.clip.x <= 0.0 {
        return 1.0;
    }
    let local = abs(spun(position - center(), vec2<f32>(draw.spin.x, -draw.spin.y)));
    let inside = min(draw.clip.x - local.x, draw.clip.y - local.y);
    return clamp(inside + 0.5, 0.0, 1.0);
}

fn surface_vertex(index: u32) -> SurfaceOut {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    let flat = draw.destination.xy + corner * draw.destination.zw;
    let point = center() + spun(flat - center(), draw.spin);
    var out: SurfaceOut;
    out.position = vec4<f32>(point / draw.output * 2.0 - 1.0, 0.0, 1.0);
    out.uv = turned(draw.source.xy + corner * draw.source.zw);
    return out;
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> SurfaceOut {
    var out = surface_vertex(index);
    if draw.see_through.x > 0.0 {
        out.background = see_through_background();
    }
    return out;
}

fn unpremultiplied(color: vec4<f32>) -> vec3<f32> {
    if color.a > 0.0 {
        return color.rgb / color.a;
    }
    return vec3<f32>(0.0);
}

fn sampled(position: vec2<f32>) -> vec3<f32> {
    return unpremultiplied(textureSampleLevel(surface, surface_sampler, turned(position), 0.0));
}

fn see_through_background() -> vec3<f32> {
    let low = draw.sample.xy;
    let high = draw.sample.zw;
    let middle = mix(low.y, high.y, 0.5);
    let a = sampled(vec2<f32>(low.x, high.y));
    let b = sampled(vec2<f32>(high.x, high.y));
    let c = sampled(vec2<f32>(low.x, middle));
    let d = sampled(vec2<f32>(high.x, middle));
    let ab = distance(a, b);
    let ac = distance(a, c);
    let ad = distance(a, d);
    let bc = distance(b, c);
    let bd = distance(b, d);
    let cd = distance(c, d);
    let sa = ab + ac + ad;
    let sb = ab + bc + bd;
    let sc = ac + bc + cd;
    let sd = ad + bd + cd;
    if sa <= min(sb, min(sc, sd)) {
        return a;
    } else if sb <= min(sc, sd) {
        return b;
    } else if sc <= sd {
        return c;
    }
    return d;
}

fn see_through(color: vec4<f32>, background: vec3<f32>) -> vec4<f32> {
    let solid = draw.see_through.y * smoothstep(0.06, 0.22, distance(unpremultiplied(color), background));
    return color * mix(draw.see_through.x, 1.0, solid);
}

@fragment
fn fs_main(surface_in: SurfaceOut) -> @location(0) vec4<f32> {
    var color = textureSampleLevel(surface, surface_sampler, surface_in.uv, 0.0);
    color.a = max(color.a, draw.ignore_alpha);
    if draw.see_through.x > 0.0 {
        color = see_through(color, surface_in.background);
    }
    return finish_surface(surface_in.position.xy, color);
}

const LIMITED_RANGE: vec2<f32> = vec2<f32>(255.0 / 219.0, 255.0 / 224.0);
const NEUTRAL_CHROMA: f32 = 128.0 / 255.0;

struct VideoOut {
    @builtin(position) position: vec4<f32>,
    @location(0) luma: vec2<f32>,
    @location(1) chroma: vec2<f32>,
    @location(2) @interpolate(flat) chroma_start: vec2<f32>,
}

@vertex
fn vs_video(@builtin(vertex_index) index: u32) -> VideoOut {
    let corner = surface_vertex(index);
    let laid = vec2<f32>(textureDimensions(auxiliary));
    let shown = vec2<f32>(textureDimensions(surface)) * 0.5 / laid;
    var out: VideoOut;
    out.position = corner.position;
    out.luma = corner.uv;
    out.chroma = 1.0 - shown * (1.0 - corner.uv - draw.sample.zw);
    out.chroma_start = 1.0 - shown + 0.5 / laid;
    return out;
}

fn video_color(luma_uv: vec2<f32>, chroma_uv: vec2<f32>) -> vec3<f32> {
    let weights = draw.sample.xy;
    let luma = textureSampleLevel(surface, surface_sampler, luma_uv, 0.0).r;
    let chroma = textureSampleLevel(auxiliary, surface_sampler, chroma_uv, 0.0).rg;
    let range = select(vec2<f32>(1.0), LIMITED_RANGE, draw.black > 0.0);
    let light = (luma - draw.black) * range.x;
    let difference = (chroma - NEUTRAL_CHROMA) * range.y * 2.0;
    let red = light + difference.y * (1.0 - weights.x);
    let blue = light + difference.x * (1.0 - weights.y);
    let green = (light - weights.x * red - weights.y * blue) / (1.0 - weights.x - weights.y);
    return clamp(vec3<f32>(red, green, blue), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_video(video: VideoOut) -> @location(0) vec4<f32> {
    let opacity = select(1.0, draw.see_through.x, draw.see_through.x > 0.0);
    let color = video_color(video.luma, max(video.chroma, video.chroma_start));
    return finish_surface(video.position.xy, vec4<f32>(color, 1.0) * opacity);
}

fn edge_color(x: f32) -> vec3<f32> {
    let uv = draw.sample.xy + vec2<f32>(x * draw.sample.z, 0.0);
    let pixel = textureSampleLevel(auxiliary, surface_sampler, uv, 0.0);
    return pixel.rgb + vec3<f32>(0.08) * (1.0 - max(pixel.a, draw.sample.w));
}

const EDGE_SAMPLES = 128u;

struct Tone {
    color: vec3<f32>,
    calm: f32,
    light: f32,
}

fn luminance(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn remembered(from_texture: texture_2d<f32>) -> Tone {
    let color = textureLoad(from_texture, vec2<i32>(0, 0), 0);
    let state = textureLoad(from_texture, vec2<i32>(1, 0), 0);
    return Tone(color.rgb, state.r, state.g);
}

fn edge_tone() -> vec4<f32> {
    var previous = edge_color(0.5 / f32(EDGE_SAMPLES));
    var activity = 0.0;
    var quiet = vec3<f32>(0.0);
    var weight = 0.0;
    var total = previous;
    for (var i = 1u; i < EDGE_SAMPLES; i++) {
        let color = edge_color((f32(i) + 0.5) / f32(EDGE_SAMPLES));
        let delta = abs(color - previous);
        let change = smoothstep(0.02, 0.07, max(delta.r, max(delta.g, delta.b)));
        activity += change;
        quiet += color * (1.0 - change);
        weight += 1.0 - change;
        total += color;
        previous = color;
    }
    let mean = total / f32(EDGE_SAMPLES);
    let color = mix(mean, quiet / max(weight, 1.0), smoothstep(0.0, 32.0, weight));
    return vec4<f32>(color, smoothstep(3.0, 7.0, activity));
}

@fragment
fn fs_tone(surface_in: SurfaceOut) -> @location(0) vec4<f32> {
    let before = remembered(surface);
    let now = edge_tone();
    let blend = draw.opacity;
    let color = mix(before.color, now.rgb, blend);
    if surface_in.position.x < 1.0 {
        return vec4<f32>(color, 1.0);
    }
    let release = draw.dim;
    let calm = mix(before.calm, now.a, select(release, blend, now.a > before.calm));
    let turns_light = select(0.58, 0.42, before.light > 0.5);
    let light = mix(before.light, step(turns_light, luminance(color)), blend);
    return vec4<f32>(calm, light, 0.0, 1.0);
}

@fragment
fn fs_titlebar(surface_in: SurfaceOut) -> @location(0) vec4<f32> {
    let shown = remembered(tone);
    let calm = smoothstep(0.1, 0.7, shown.calm);
    let extended = edge_color(surface_in.uv.x);
    var bg = vec4<f32>(mix(extended, shown.color, calm), 1.0);
    var ink = textureSampleLevel(surface, surface_sampler, surface_in.uv, 0.0);
    let light = mix(step(0.5, luminance(extended)), smoothstep(0.35, 0.65, shown.light), calm);
    if abs(ink.r - ink.b) < 0.01 {
        ink = vec4<f32>(mix(ink.rgb, vec3<f32>(ink.a) - ink.rgb, light), ink.a);
    }
    if draw.see_through.x > 0.0 {
        bg *= draw.see_through.x;
    }
    return finish_surface(surface_in.position.xy, ink + bg * (1.0 - ink.a));
}

fn finish_surface(position: vec2<f32>, pixel: vec4<f32>) -> vec4<f32> {
    var color = vec4<f32>(pixel.rgb * (1.0 - draw.dim), pixel.a);
    if draw.radius < 0.0 {
        return color * draw.opacity * clip_coverage(position);
    }
    let distance = shape_distance(position, draw.shape, draw.radius, draw.round);
    if draw.outline > 0.0 {
        let band = clamp(distance + draw.outline + 0.5, 0.0, 1.0) * OUTLINE.a;
        color = color * (1.0 - band) + vec4<f32>(OUTLINE.rgb, 1.0) * band;
    }
    return color * clamp(0.5 - distance, 0.0, 1.0) * draw.opacity;
}

fn toned(value: f32) -> vec4<f32> {
    let at = (clamp(value, 0.0, 1.0) * (TONE_ENTRIES - 1.0) + 0.5) / TONE_ENTRIES;
    return textureSampleLevel(auxiliary, surface_sampler, vec2<f32>(at, 0.5), 0.0);
}

@fragment
fn fs_finish(surface_in: SurfaceOut) -> @location(0) vec4<f32> {
    let color = textureSampleLevel(surface, surface_sampler, surface_in.uv, 0.0);
    let toned = vec4<f32>(toned(color.r).r, toned(color.g).g, toned(color.b).b, 1.0);
    return toned * draw.opacity * clip_coverage(surface_in.position.xy);
}
