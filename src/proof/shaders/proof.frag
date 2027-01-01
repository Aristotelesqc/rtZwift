// Follows the #version and #define lines added by src/proof/pass.rs:
// MULTISAMPLED reads and writes each sample on its own. TINT adds the color.

#ifdef MULTISAMPLED
layout(location = 0) uniform sampler2DMS scene;
#define SAMPLE gl_SampleID
#else
layout(location = 0) uniform sampler2D scene;
#define SAMPLE 0
#endif

layout(location = 0) out vec4 result;

void main() {
    vec4 color = texelFetch(scene, ivec2(gl_FragCoord.xy), SAMPLE);
#ifdef TINT
    // Values as stored: encoded ones for an sRGB scene. Alpha is not written.
    color.rgb = mix(color.rgb, vec3(1.0, 0.0, 1.0), 0.5);
#endif
    result = color;
}
