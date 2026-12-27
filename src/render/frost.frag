#version 100

//_DEFINES_

// Smears a picture along a line, or copies it to a smaller one. All pictures here are
// opaque, and only a part of each texture is in use.

precision highp float;

uniform sampler2D tex;
uniform float alpha;
varying vec2 v_coords;

// Size of the texture and of the part in use, in its px.
uniform vec2 u_whole;
uniform vec2 u_part;
// Which way, or nowhere for a copy. A copy to half the size is the mean of four px,
// because each px of it is right between them.
uniform vec2 u_along;
// Standard deviation of the bell curve, in px of the texture.
uniform float u_sigma;

// What is beyond the edge looks like the last px before it.
vec3 at(vec2 p) {
    return texture2D(tex, clamp(p, vec2(0.5), u_part - 0.5) / u_whole).rgb;
}

void main() {
    vec2 p = v_coords * u_whole;
    vec3 sum = at(p);
    float total = 1.0;
    if (u_along.x + u_along.y > 0.0) {
        // A point between two px is a mix of both, so one look is enough for them.
        for (int i = 0; i < 8; i++) {
            float near = float(2 * i + 1);
            if (near > 3.0 * u_sigma) {
                break;
            }
            vec2 distances = vec2(near, near + 1.0) / u_sigma;
            vec2 weights = exp(-0.5 * distances * distances);
            float weight = weights.x + weights.y;
            vec2 off = u_along * (near + weights.y / weight);
            sum += weight * (at(p + off) + at(p - off));
            total += 2.0 * weight;
        }
    }
    gl_FragColor = vec4(sum / total, 1.0) * alpha;
}
