// Draws one layer of a window. Everything is worked out on the undeformed
// window, in px from its top left corner, so borders and corners bend along
// with the sheet. All colours have premultiplied alpha.
//
// CONTENTS  the window itself: its pixels inside of a border, below its tabs
// FILL      the same with a plain colour in place of the pixels
// SHADOW    a soft shadow around, but not underneath, the window

#extension GL_OES_standard_derivatives : enable
precision highp float;

varying vec2 v_local;
// The same point on the output.
varying vec2 v_place;

uniform vec2 u_size;
uniform float u_radius;
uniform float u_border;
// The border is a gradient between these.
uniform vec4 u_color;
uniform vec4 u_color_end;
uniform vec4 u_fill;
uniform float u_alpha;

// Signed distance to the edge of a box with rounded corners.
float box(vec2 p, vec2 size, float radius) {
    vec2 q = abs(p - size * 0.5) - size * 0.5 + radius;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - radius;
}

// How much of a pixel is on the inside of an edge.
float coverage(float distance, float pixel) {
    return clamp(0.5 - distance / pixel, 0.0, 1.0);
}

#ifdef CONTENTS
uniform sampler2D u_texture;
uniform vec2 u_texture_size;
// The part of the texture that shows the window.
uniform vec2 u_contents;
uniform float u_supersample;
// The tabs. Only the lowest part of them shows, this high.
uniform sampler2D u_strip;
uniform vec2 u_strip_size;
uniform float u_head;

// A window that has not caught up with its new size yet, or refuses to, has
// nothing to show beyond its last pixel. Let that one fade out.
vec4 contents(vec2 p) {
    vec4 color;
    vec2 nearest;
    if (p.y < u_head) {
        p.y += u_strip_size.y - u_head;
        nearest = clamp(p, vec2(0.5), max(u_strip_size - 0.5, vec2(0.5)));
        color = texture2D(u_strip, nearest / u_strip_size);
    } else {
        p.y -= u_head;
        nearest = clamp(p, vec2(0.5), max(u_contents - 0.5, vec2(0.5)));
        color = texture2D(u_texture, nearest / u_texture_size);
    }
    return mix(color, u_fill, smoothstep(0.5, 72.0, distance(p, nearest)));
}

// How much of the contents can be seen, and how much darker all of it is.
uniform float u_opacity;
uniform float u_dim;
// What is behind the window, out of focus: whether there is such a picture, the part of
// the texture that is in use, where it starts on the output, and how many px of the
// output each of its px stands for.
uniform float u_frosted;
uniform sampler2D u_frost;
uniform vec2 u_frost_size;
uniform vec2 u_frost_part;
uniform vec2 u_frost_start;
uniform float u_frost_ratio;

vec3 frost() {
    vec2 p = (v_place - u_frost_start) / u_frost_ratio;
    vec3 color = texture2D(u_frost, clamp(p, vec2(0.5), u_frost_part - 0.5) / u_frost_size).rgb;
    // Such a smooth picture has so few colours that one can see where they change. A
    // little noise, less than one step of them, hides that.
    float noise = fract(52.9829189 * fract(dot(floor(v_place), vec2(0.06711056, 0.00583715))));
    return clamp(color + (noise - 0.5) / 255.0, 0.0, 1.0);
}
#endif

#ifdef SHADOW
uniform vec2 u_offset;
uniform float u_spread;
#else
// How far the window is tilted, in radians, towards the side further away.
uniform vec2 u_tilt;
uniform float u_glare;

// A window is a pane of glass, and glass is a mirror. While it lies flat it has
// nothing to show there, but when it tilts a lamp comes into view on the side that
// is further away, and wanders across the pane the more it tilts. The side that
// turns away from the light gets darker, the other one brighter.
vec4 lit(vec4 color, vec2 p) {
    float tilt = length(u_tilt);
    if (u_glare * tilt < 0.001) {
        return color;
    }
    // From -1 on the near edge to 1 on the far one. The lamp hangs a little askew.
    vec2 away = u_tilt / tilt;
    vec2 place = 2.0 * p / u_size - 1.0;
    float along = dot(place, away) / (abs(away.x) + abs(away.y));
    float across = dot(place, vec2(-away.y, away.x));
    float lamp = 1.35 - 2.4 * tilt + 0.22 * across;
    float strength = u_glare * smoothstep(0.02, 0.35, tilt);
    // Sharp in the middle, with a soft glow around it.
    float off = (along - lamp) * (along - lamp);
    float shine = strength * (0.55 * exp(-off / 0.017) + 0.45 * exp(-off / 0.25));
    color.rgb *= 1.0 - 0.6 * strength * max(along, 0.0);
    color.rgb += (color.a - color.rgb) * clamp(shine, 0.0, 1.0);
    return color;
}
#endif

void main() {
    vec2 dx = dFdx(v_local);
    vec2 dy = dFdy(v_local);
    float pixel = max(0.5 * (length(dx) + length(dy)), 0.0001);
    float outer = coverage(box(v_local, u_size, u_radius), pixel);

#ifdef SHADOW
    float d = box(v_local - u_offset, u_size, u_radius + u_spread * 0.25);
    float shade = 1.0 - smoothstep(-0.55 * u_spread, u_spread, d);
    gl_FragColor = u_color * (shade * shade * (1.0 - outer) * u_alpha);
#else
    vec2 p = v_local - u_border;
    float inner_radius = max(u_radius - u_border, 0.0);
    float inner = coverage(box(p, u_size - 2.0 * u_border, inner_radius), pixel);

#ifdef CONTENTS
    vec4 inside;
    if (u_supersample > 0.5) {
        inside = 0.25 * (contents(p + 0.125 * dx + 0.375 * dy)
                       + contents(p - 0.375 * dx + 0.125 * dy)
                       + contents(p + 0.375 * dx - 0.125 * dy)
                       + contents(p - 0.125 * dx - 0.375 * dy));
    } else {
        inside = contents(p);
    }
    inside *= u_opacity;
    if (u_frosted > 0.5) {
        inside += vec4(frost(), 1.0) * (1.0 - inside.a);
    }
    inside.rgb *= 1.0 - u_dim;
#else
    vec4 inside = u_fill;
#endif

    float along = clamp(dot(v_local / u_size, vec2(0.5)), 0.0, 1.0);
    vec4 border = mix(u_color, u_color_end, along);
    gl_FragColor = lit(mix(border, inside, inner), v_local) * (outer * u_alpha);
#endif
}
