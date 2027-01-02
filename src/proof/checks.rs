//! Every reason not to draw (ADR 0003 §2). All checks run before the first
//! state write, except the search for a free texture unit, which only changes
//! `GL_ACTIVE_TEXTURE` and restores it.

use super::boundary::Target;
use super::gl::*;
use super::guard::{Profile, MAX_CLIP_DISTANCES_COVERED};

macro_rules! reasons {
    ($($(#[$doc:meta])* $name:ident = $text:literal,)*) => {
        /// Why nothing was drawn.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Reason {
            $($(#[$doc])* $name,)*
        }

        impl Reason {
            pub const ALL: &'static [Self] = &[$(Self::$name,)*];

            /// Name in the log.
            pub const fn text(self) -> &'static str {
                match self {
                    $(Self::$name => $text,)*
                }
            }
        }
    };
}

reasons! {
    /// Another context or window than the presenting pair.
    OtherPair = "other-context-or-window",
    OldContext = "opengl-older-than-4.5",
    MissingFunction = "missing-opengl-function",
    UnknownProfile = "unknown-context-profile",
    ClipDistances = "too-many-clip-distances",
    /// The driver did not compile a shader of ours.
    ShaderFailed = "shader-failed",
    DisplayList = "display-list-open",
    /// `GL_FEEDBACK` or `GL_SELECT`: a draw would write to the host's buffer.
    RenderMode = "feedback-or-selection-mode",
    TransformFeedback = "transform-feedback-active",
    ConditionalRender = "conditional-rendering",
    /// A begin or end was seen while a display list was being compiled.
    ConditionalRenderUnknown = "conditional-rendering-unknown",
    OpenQuery = "host-query-open",
    ProgramNotRestorable = "host-program-deleted-or-unlinked",
    /// Binding another program resets the host's choice of subroutines.
    Subroutines = "host-program-has-subroutines",
    WindowFramebuffer = "window-framebuffer",
    IncompleteFramebuffer = "incomplete-framebuffer",
    NotOneColorImage = "not-one-color-image",
    /// Deleted by a sharing context while still attached.
    DeletedImage = "color-image-deleted",
    /// Layered, one layer, a cube map face or another kind of texture.
    UnsupportedTexture = "unsupported-texture-kind",
    MipLevel = "mip-level-not-0",
    Format = "unsupported-format",
    Samples = "unsupported-sample-count",
    VendorState = "vendor-state",
    NoFreeTextureUnit = "no-free-texture-unit",
    /// The driver refused the proxy's own texture or framebuffer.
    NoScratchTexture = "no-scratch-texture",
}

/// `detail` is an OpenGL value that helps to understand the reason, or 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Skip {
    pub reason: Reason,
    pub detail: u32,
}

const fn skip(reason: Reason) -> Skip {
    Skip { reason, detail: 0 }
}

/// A vendor state that can discard fragments, or change their coverage,
/// samples, shading rate or position (ADR 0003 §2).
struct VendorState {
    extension: &'static str,
    value: u32,
    /// Whether a draw could be affected now.
    is_active: fn(&dyn Gl, u32) -> bool,
}

const fn vendor_switch(extension: &'static str, value: u32) -> VendorState {
    VendorState {
        extension,
        value,
        is_active: |gl, value| gl.is_enabled(value),
    }
}

/// Every vendor state that is checked.
static VENDOR_STATES: [VendorState; 15] = [
    VendorState {
        extension: "GL_AMD_depth_clamp_separate",
        value: 0x901E, // GL_DEPTH_CLAMP_NEAR_AMD, then _FAR_AMD
        // The guard handles GL_DEPTH_CLAMP, which always sets both.
        is_active: |gl, near| gl.is_enabled(near) != gl.is_enabled(near + 1),
    },
    vendor_switch("GL_EXT_depth_bounds_test", 0x8890),
    VendorState {
        extension: "GL_EXT_window_rectangles",
        value: 0x8F13, // GL_WINDOW_RECTANGLE_MODE_EXT
        // Exclusive with no rectangle is the initial state. Inclusive with no
        // rectangle discards everything. GL_NUM_WINDOW_RECTANGLES_EXT.
        is_active: |gl, mode| gl.int(mode) != 0x8F11 || gl.int(0x8F15) != 0,
    },
    vendor_switch("GL_NV_shading_rate_image", 0x9563),
    vendor_switch("GL_NV_primitive_shading_rate", 0x95B1),
    vendor_switch("GL_NV_fragment_coverage_to_color", 0x92DD),
    vendor_switch("GL_NV_conservative_raster", 0x9346),
    vendor_switch("GL_INTEL_conservative_rasterization", 0x83FE),
    vendor_switch("GL_EXT_raster_multisample", 0x9327),
    vendor_switch("GL_NV_framebuffer_mixed_samples", 0x9327),
    VendorState {
        extension: "GL_NV_framebuffer_mixed_samples",
        value: 0x9332, // GL_COVERAGE_MODULATION_NV
        is_active: |gl, value| gl.int(value) != NONE as i32,
    },
    VendorState {
        extension: "GL_NV_viewport_swizzle",
        value: 0x9358, // GL_VIEWPORT_SWIZZLE_X_NV, then Y, Z and W
        // The initial values are POSITIVE_X, _Y, _Z and _W.
        is_active: |gl, x| (0..4).any(|i| gl.int_at(x + i, 0) != 0x9350 + 2 * i as i32),
    },
    VendorState {
        extension: "GL_NV_scissor_exclusive",
        value: 0x9555,
        is_active: |gl, value| gl.is_enabled_at(value, 0),
    },
    vendor_switch("GL_NV_representative_fragment_test", 0x937F),
    VendorState {
        extension: "GL_NV_clip_space_w_scaling",
        value: 0x937C, // GL_VIEWPORT_POSITION_W_SCALE_NV
        // NVIDIA's driver 621.40 answers glIsEnabled with GL_INVALID_ENUM, which
        // the host would find. Coefficients of 0, the initial values, have no
        // effect even where the scaling is on.
        is_active: |gl, _| gl.w_scale0() != [0.0; 2],
    },
];

/// Queries whose result a draw changes, and the streams they have.
/// `GL_TIME_ELAPSED` is allowed: the pass only adds its own time.
const QUERIES: [u32; 3] = [
    0x8914, // GL_SAMPLES_PASSED
    0x8C2F, // GL_ANY_SAMPLES_PASSED
    0x8D6A, // GL_ANY_SAMPLES_PASSED_CONSERVATIVE
];
const PRIMITIVES_GENERATED: u32 = 0x8C87;
const PIPELINE_STATISTICS: [u32; 11] = [
    0x82EE, // GL_VERTICES_SUBMITTED
    0x82EF, // GL_PRIMITIVES_SUBMITTED
    0x82F0, // GL_VERTEX_SHADER_INVOCATIONS
    0x82F1, // GL_TESS_CONTROL_SHADER_PATCHES
    0x82F2, // GL_TESS_EVALUATION_SHADER_INVOCATIONS
    0x887F, // GL_GEOMETRY_SHADER_INVOCATIONS
    0x82F3, // GL_GEOMETRY_SHADER_PRIMITIVES_EMITTED
    0x82F4, // GL_FRAGMENT_SHADER_INVOCATIONS
    0x82F5, // GL_COMPUTE_SHADER_INVOCATIONS
    0x82F6, // GL_CLIPPING_INPUT_PRIMITIVES
    0x82F7, // GL_CLIPPING_OUTPUT_PRIMITIVES
];

/// What never changes in a context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context {
    pub profile: Profile,
    texture_units: u32,
    vertex_streams: u32,
    draw_buffers: u32,
    pipeline_statistics: bool,
    /// One bit per entry of [`VENDOR_STATES`].
    vendor_states: u32,
    nv_coverage_samples: bool,
    nv_texture_samples: bool,
    amd_storage_samples: bool,
}

/// Needs only functions of OpenGL 1.1, so it can run before the others are
/// resolved. `version_text` is `GL_VERSION`.
pub fn check_version(version_text: &str) -> Result<(), Skip> {
    match crate::hooks::parse_gl_version(version_text) {
        Some(version) if version >= (4, 5) => Ok(()),
        _ => Err(skip(Reason::OldContext)),
    }
}

impl Context {
    pub fn read(gl: &impl Gl) -> Result<Self, Skip> {
        check_version(&gl.version_text())?;
        let count = |name| u32::try_from(gl.int(name)).unwrap_or(0);
        const CORE: u32 = 1;
        const COMPATIBILITY: u32 = 2;
        const FORWARD_COMPATIBLE: u32 = 1;
        let compatibility = match count(CONTEXT_PROFILE_MASK) & (CORE | COMPATIBILITY) {
            CORE => false,
            // Such a context has no deprecated state.
            COMPATIBILITY => count(CONTEXT_FLAGS) & FORWARD_COMPATIBLE == 0,
            0 => gl.has_extension("GL_ARB_compatibility"),
            _ => return Err(skip(Reason::UnknownProfile)),
        };
        let clip_distances = count(MAX_CLIP_DISTANCES);
        if clip_distances > MAX_CLIP_DISTANCES_COVERED {
            return Err(skip(Reason::ClipDistances));
        }
        let version = (gl.int(MAJOR_VERSION), gl.int(MINOR_VERSION));
        let vendor_states = VENDOR_STATES
            .iter()
            .enumerate()
            .fold(0, |bits, (i, state)| {
                bits | u32::from(gl.has_extension(state.extension)) << i
            });
        Ok(Self {
            profile: Profile {
                compatibility,
                clip_distances,
            },
            texture_units: count(MAX_COMBINED_TEXTURE_IMAGE_UNITS),
            vertex_streams: count(MAX_VERTEX_STREAMS).max(1),
            draw_buffers: count(MAX_DRAW_BUFFERS),
            pipeline_statistics: version >= (4, 6)
                || gl.has_extension("GL_ARB_pipeline_statistics_query"),
            vendor_states,
            nv_texture_samples: gl.has_extension("GL_NV_texture_multisample"),
            nv_coverage_samples: gl.has_extension("GL_NV_framebuffer_multisample_coverage"),
            amd_storage_samples: gl.has_extension("GL_AMD_framebuffer_multisample_advanced"),
        })
    }
}

/// What the hooks know about `glBeginConditionalRender`, which OpenGL cannot be
/// asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConditionalRender {
    pub active: bool,
    pub unknown: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneImage {
    Texture(u32),
    Renderbuffer(u32),
}

/// The color image that the pass reads and replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scene {
    pub image: SceneImage,
    pub size: Size,
    /// 0 if the image is not multisampled.
    pub samples: i32,
    /// Format of the copy, which holds the same bits.
    pub copy_format: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cleared {
    pub scene: Scene,
    pub texture_unit: u32,
    /// The host is measuring its own GPU time, which will include the pass.
    pub host_timer_open: bool,
}

/// Runs every check, in the order of ADR 0003 §2.
pub fn check(
    gl: &impl Gl,
    context: &Context,
    conditional: ConditionalRender,
    target: Target,
) -> Result<Cleared, Skip> {
    let Target::BoundDrawFramebuffer = target;
    check_modes(gl, context, conditional)?;
    check_queries(gl, context)?;
    check_program(gl)?;
    let scene = find_scene(gl, context)?;
    check_vendor_states(gl, context)?;
    Ok(Cleared {
        scene,
        host_timer_open: gl.current_query(TIME_ELAPSED, 0) != 0,
        texture_unit: find_texture_unit(gl, context)?,
    })
}

fn check_modes(
    gl: &impl Gl,
    context: &Context,
    conditional: ConditionalRender,
) -> Result<(), Skip> {
    if context.profile.compatibility {
        // Between glBegin and glEnd every query fails, and this is then -1.
        if gl.int(LIST_INDEX) != 0 {
            return Err(skip(Reason::DisplayList));
        }
        if gl.int(RENDER_MODE) != RENDER {
            return Err(skip(Reason::RenderMode));
        }
    }
    // Also true while it is paused.
    if gl.int(TRANSFORM_FEEDBACK_ACTIVE) != 0 {
        return Err(skip(Reason::TransformFeedback));
    }
    if conditional.unknown {
        return Err(skip(Reason::ConditionalRenderUnknown));
    }
    if conditional.active {
        return Err(skip(Reason::ConditionalRender));
    }
    Ok(())
}

fn check_queries(gl: &impl Gl, context: &Context) -> Result<(), Skip> {
    let refuse_open = |target, stream| match gl.current_query(target, stream) {
        0 => Ok(()),
        _ => Err(Skip {
            reason: Reason::OpenQuery,
            detail: target,
        }),
    };
    for target in QUERIES {
        refuse_open(target, 0)?;
    }
    for stream in 0..context.vertex_streams {
        refuse_open(PRIMITIVES_GENERATED, stream)?;
    }
    if context.pipeline_statistics {
        for target in PIPELINE_STATISTICS {
            refuse_open(target, 0)?;
        }
    }
    Ok(())
}

/// A deleted program would be destroyed when the proxy's replaces it, and one
/// that failed a later link could not be bound again.
fn check_program(gl: &impl Gl) -> Result<(), Skip> {
    let program = gl.int(CURRENT_PROGRAM) as u32;
    if program != 0
        && (gl.program_int(program, DELETE_STATUS) != 0
            || gl.program_int(program, LINK_STATUS) != 1)
    {
        return Err(skip(Reason::ProgramNotRestorable));
    }
    check_subroutines(gl, program)
}

/// The choice of subroutines belongs to the context, and every change of the
/// program in use resets it, without an error.
fn check_subroutines(gl: &impl Gl, program: u32) -> Result<(), Skip> {
    // `glGetProgramStageiv` would fail on a program without that stage.
    let check = |program: u32| {
        for interface in SUBROUTINE_UNIFORMS {
            if program != 0 && gl.program_resources(program, interface) != 0 {
                return Err(Skip {
                    reason: Reason::Subroutines,
                    detail: interface,
                });
            }
        }
        Ok(())
    };
    check(program)?;
    // Without a current program, each stage comes from the pipeline.
    let pipeline = gl.int(PROGRAM_PIPELINE_BINDING) as u32;
    if program == 0 && pipeline != 0 {
        for stage in SHADER_STAGES {
            check(gl.pipeline_int(pipeline, stage) as u32)?;
        }
    }
    Ok(())
}

const SHADER_STAGES: [u32; 6] = [
    0x8B31, // GL_VERTEX_SHADER
    0x8E88, // GL_TESS_CONTROL_SHADER
    0x8E87, // GL_TESS_EVALUATION_SHADER
    0x8DD9, // GL_GEOMETRY_SHADER
    0x8B30, // GL_FRAGMENT_SHADER
    0x91B9, // GL_COMPUTE_SHADER
];
const SUBROUTINE_UNIFORMS: [u32; 6] = [
    0x92EE, // GL_VERTEX_SUBROUTINE_UNIFORM
    0x92EF, // GL_TESS_CONTROL_SUBROUTINE_UNIFORM
    0x92F0, // GL_TESS_EVALUATION_SUBROUTINE_UNIFORM
    0x92F1, // GL_GEOMETRY_SUBROUTINE_UNIFORM
    0x92F2, // GL_FRAGMENT_SUBROUTINE_UNIFORM
    0x92F3, // GL_COMPUTE_SUBROUTINE_UNIFORM
];

fn find_scene(gl: &impl Gl, context: &Context) -> Result<Scene, Skip> {
    if gl.int(DRAW_FRAMEBUFFER_BINDING) == 0 {
        return Err(skip(Reason::WindowFramebuffer));
    }
    let status = gl.draw_framebuffer_status();
    if status != FRAMEBUFFER_COMPLETE {
        return Err(Skip {
            reason: Reason::IncompleteFramebuffer,
            detail: status,
        });
    }

    let mut drawn = (0..context.draw_buffers)
        .map(|i| gl.int(DRAW_BUFFER0 + i) as u32)
        .filter(|&buffer| buffer != NONE);
    let attachment = match (drawn.next(), drawn.next()) {
        // Draw buffer 0 may be off: what counts is the image that the host
        // draws to.
        (Some(buffer), None) if is_color_attachment(buffer) => buffer,
        _ => return Err(skip(Reason::NotOneColorImage)),
    };
    // The name can only be asked for once there is an object.
    let name = || gl.attachment_int(attachment, ATTACHMENT_OBJECT_NAME) as u32;
    let (image, size, samples, format) =
        match gl.attachment_int(attachment, ATTACHMENT_OBJECT_TYPE) as u32 {
            kind if kind == TEXTURE as u32 => find_texture(gl, context, attachment, name())?,
            RENDERBUFFER => find_renderbuffer(gl, context, name())?,
            _ => return Err(skip(Reason::NotOneColorImage)),
        };
    let copy_format = copy_format(format).ok_or(Skip {
        reason: Reason::Format,
        detail: format,
    })?;
    if samples > 0 && !gl.supports_samples(copy_format, samples) {
        return Err(Skip {
            reason: Reason::Samples,
            detail: samples as u32,
        });
    }
    Ok(Scene {
        image,
        size,
        samples,
        copy_format,
    })
}

type Image = (SceneImage, Size, i32, u32);

fn find_texture(
    gl: &impl Gl,
    context: &Context,
    attachment: u32,
    name: u32,
) -> Result<Image, Skip> {
    if !gl.is_texture(name) {
        return Err(skip(Reason::DeletedImage));
    }
    // One layer of an array is found later, by `Driver::run`: nothing here tells
    // layer 0 of an array from a plain texture.
    if gl.attachment_int(attachment, ATTACHMENT_LAYERED) != 0
        || gl.attachment_int(attachment, ATTACHMENT_CUBE_MAP_FACE) != 0
    {
        return Err(skip(Reason::UnsupportedTexture));
    }
    let level = gl.attachment_int(attachment, ATTACHMENT_TEXTURE_LEVEL);
    if level != 0 {
        return Err(Skip {
            reason: Reason::MipLevel,
            detail: level as u32,
        });
    }
    let size = Size {
        width: gl.texture_level_int(name, TEXTURE_WIDTH),
        height: gl.texture_level_int(name, TEXTURE_HEIGHT),
    };
    let samples = gl.texture_level_int(name, TEXTURE_SAMPLES);
    // Fewer stored colors than coverage samples: the copy would not match. The
    // extension does not say that an ordinary texture has anything but 0.
    if samples > 0
        && context.nv_texture_samples
        && ![0, samples].contains(&gl.texture_level_int(name, TEXTURE_COLOR_SAMPLES_NV))
    {
        return Err(Skip {
            reason: Reason::Samples,
            detail: samples as u32,
        });
    }
    let format = gl.texture_level_int(name, TEXTURE_INTERNAL_FORMAT) as u32;
    Ok((SceneImage::Texture(name), size, samples, format))
}

fn find_renderbuffer(gl: &impl Gl, context: &Context, name: u32) -> Result<Image, Skip> {
    if !gl.is_renderbuffer(name) {
        return Err(skip(Reason::DeletedImage));
    }
    let size = Size {
        width: gl.renderbuffer_int(name, RENDERBUFFER_WIDTH),
        height: gl.renderbuffer_int(name, RENDERBUFFER_HEIGHT),
    };
    let samples = gl.renderbuffer_int(name, RENDERBUFFER_SAMPLES);
    // Fewer stored colors than coverage samples: no texture can copy that.
    for (exposed, stored) in [
        (context.nv_coverage_samples, RENDERBUFFER_COLOR_SAMPLES_NV),
        (
            context.amd_storage_samples,
            RENDERBUFFER_STORAGE_SAMPLES_AMD,
        ),
    ] {
        if exposed && gl.renderbuffer_int(name, stored) != samples {
            return Err(Skip {
                reason: Reason::Samples,
                detail: samples as u32,
            });
        }
    }
    let format = gl.renderbuffer_int(name, RENDERBUFFER_INTERNAL_FORMAT) as u32;
    Ok((SceneImage::Renderbuffer(name), size, samples, format))
}

/// Each format here has passed the `identity` test of `scripts/test_gl_proof.py`.
/// An sRGB image is copied to its linear twin, so that the encoded values pass
/// through unchanged.
fn copy_format(format: u32) -> Option<u32> {
    const RGBA8: u32 = 0x8058;
    const SRGB8_ALPHA8: u32 = 0x8C43;
    const RGB10_A2: u32 = 0x8059;
    const R11F_G11F_B10F: u32 = 0x8C3A;
    const RGBA16F: u32 = 0x881A;
    const RGBA16: u32 = 0x805B;
    match format {
        RGBA8 | SRGB8_ALPHA8 => Some(RGBA8),
        RGB10_A2 | R11F_G11F_B10F | RGBA16F | RGBA16 => Some(format),
        _ => None,
    }
}

fn check_vendor_states(gl: &impl Gl, context: &Context) -> Result<(), Skip> {
    for (i, state) in VENDOR_STATES.iter().enumerate() {
        if context.vendor_states >> i & 1 == 1 && (state.is_active)(gl, state.value) {
            return Err(Skip {
                reason: Reason::VendorState,
                detail: state.value,
            });
        }
    }
    Ok(())
}

/// How many units are looked at, from the last one down.
pub const TEXTURE_UNITS_TRIED: u32 = 8;

/// A unit where nothing that the pass replaces is bound. Names cannot be
/// trusted here: a sharing context can delete one and reuse it.
fn find_texture_unit(gl: &impl Gl, context: &Context) -> Result<u32, Skip> {
    let active = gl.int(ACTIVE_TEXTURE) as u32;
    let first = context.texture_units.saturating_sub(TEXTURE_UNITS_TRIED);
    let free = (first..context.texture_units).rev().find(|&unit| {
        gl.set_active_texture(TEXTURE0 + unit);
        [
            TEXTURE_BINDING_2D,
            TEXTURE_BINDING_2D_MULTISAMPLE,
            SAMPLER_BINDING,
        ]
        .into_iter()
        .all(|binding| gl.int(binding) == 0)
    });
    gl.set_active_texture(active);
    free.ok_or(skip(Reason::NoFreeTextureUnit))
}

#[cfg(test)]
mod tests {
    use super::super::mock::MockGl;
    use super::*;

    const INACTIVE: ConditionalRender = ConditionalRender {
        active: false,
        unknown: false,
    };
    const COLOR1: u32 = COLOR_ATTACHMENT0 + 1;

    /// A context with a scene that passes every check: texture 40, RGBA8.
    fn good() -> MockGl {
        let gl = MockGl::new(true);
        gl.set_int(DRAW_FRAMEBUFFER_BINDING, 9);
        gl.answer("status", 0, 0, FRAMEBUFFER_COMPLETE as i32);
        gl.set_int(DRAW_BUFFER0, COLOR_ATTACHMENT0 as i32);
        for attachment in [COLOR_ATTACHMENT0, COLOR1] {
            gl.answer("attachment", attachment, ATTACHMENT_OBJECT_TYPE, TEXTURE);
            gl.answer("attachment", attachment, ATTACHMENT_OBJECT_NAME, 40);
        }
        gl.answer("is_texture", 40, 0, 1);
        for (name, value) in [
            (TEXTURE_WIDTH, 640),
            (TEXTURE_HEIGHT, 360),
            (TEXTURE_INTERNAL_FORMAT, 0x8058),
        ] {
            gl.answer("texture_int", 40, name, value);
        }
        gl.set_int(CURRENT_PROGRAM, 13);
        gl.answer("program", 13, LINK_STATUS, 1);
        gl
    }

    fn run(gl: &MockGl) -> Result<Cleared, Skip> {
        run_with(gl, INACTIVE)
    }

    fn run_with(gl: &MockGl, conditional: ConditionalRender) -> Result<Cleared, Skip> {
        let context = Context::read(gl)?;
        check(gl, &context, conditional, Target::BoundDrawFramebuffer)
    }

    fn reason(gl: &MockGl) -> Option<Reason> {
        let before = gl.state();
        let result = run(gl);
        assert_eq!(gl.state(), before, "{result:?} changed a state");
        result.err().map(|skip| skip.reason)
    }

    #[test]
    fn a_plain_scene_passes_and_only_the_active_unit_is_touched() {
        let gl = good();
        let before = gl.state();
        let cleared = run(&gl).expect("passes");
        assert_eq!(
            cleared,
            Cleared {
                scene: Scene {
                    image: SceneImage::Texture(40),
                    size: Size {
                        width: 640,
                        height: 360
                    },
                    samples: 0,
                    copy_format: 0x8058,
                },
                texture_unit: 31,
                host_timer_open: false,
            }
        );
        assert_eq!(gl.state(), before);
        assert_eq!(gl.writes(), 2, "select a unit, then select the old one");
    }

    /// `change` makes one thing wrong, which must give `expected` before any
    /// state is written.
    fn refused(expected: Reason, change: impl FnOnce(&MockGl)) {
        let gl = good();
        change(&gl);
        assert_eq!(reason(&gl), Some(expected));
        assert_eq!(gl.writes(), 0, "{expected:?}");
    }

    #[test]
    fn each_condition_is_refused_before_any_write() {
        refused(Reason::OldContext, |gl| gl.version.set("4.4.0 mock"));
        refused(Reason::UnknownProfile, |gl| {
            gl.set_int(CONTEXT_PROFILE_MASK, 3);
        });
        refused(Reason::DisplayList, |gl| gl.set_int(LIST_INDEX, 1));
        refused(Reason::DisplayList, |gl| gl.set_int(LIST_INDEX, -1));
        refused(Reason::RenderMode, |gl| gl.set_int(RENDER_MODE, 0x1C01));
        refused(Reason::TransformFeedback, |gl| {
            gl.set_int(TRANSFORM_FEEDBACK_ACTIVE, 1);
        });
        for target in QUERIES.into_iter().chain(PIPELINE_STATISTICS) {
            refused(Reason::OpenQuery, |gl| gl.answer("query", target, 0, 5));
        }
        for stream in 0..4 {
            refused(Reason::OpenQuery, |gl| {
                gl.answer("query", PRIMITIVES_GENERATED, stream, 5);
            });
        }
        refused(Reason::ProgramNotRestorable, |gl| {
            gl.answer("program", 13, DELETE_STATUS, 1);
        });
        refused(Reason::ProgramNotRestorable, |gl| {
            gl.answer("program", 13, LINK_STATUS, 0);
        });
        refused(Reason::Subroutines, |gl| {
            gl.answer("resources", 13, 0x92F2, 1);
        });
        refused(Reason::Subroutines, |gl| {
            gl.set_int(CURRENT_PROGRAM, 0);
            gl.set_int(PROGRAM_PIPELINE_BINDING, 6);
            gl.answer("pipeline", 6, 0x8B31, 14);
            gl.answer("resources", 14, 0x92EE, 1);
        });
        refused(Reason::WindowFramebuffer, |gl| {
            gl.set_int(DRAW_FRAMEBUFFER_BINDING, 0);
        });
        refused(Reason::IncompleteFramebuffer, |gl| {
            gl.answer("status", 0, 0, 0x8CD6);
        });
        refused(Reason::NotOneColorImage, |gl| gl.set_int(DRAW_BUFFER0, 0));
        refused(Reason::NotOneColorImage, |gl| {
            gl.set_int(DRAW_BUFFER0 + 1, COLOR1 as i32);
        });
        refused(Reason::DeletedImage, |gl| {
            gl.answer("is_texture", 40, 0, 0);
        });
        refused(Reason::UnsupportedTexture, |gl| {
            gl.answer("attachment", COLOR_ATTACHMENT0, ATTACHMENT_LAYERED, 1);
        });
        refused(Reason::UnsupportedTexture, |gl| {
            gl.answer(
                "attachment",
                COLOR_ATTACHMENT0,
                ATTACHMENT_CUBE_MAP_FACE,
                0x8515,
            );
        });
        refused(Reason::MipLevel, |gl| {
            gl.answer("attachment", COLOR_ATTACHMENT0, ATTACHMENT_TEXTURE_LEVEL, 1);
        });
        // RGBA32F, RGBA8UI, RGBA8_SNORM and the unsized RGBA.
        for format in [0x8814, 0x8D7C, 0x8F97, 0x1908] {
            refused(Reason::Format, |gl| {
                gl.answer("texture_int", 40, TEXTURE_INTERNAL_FORMAT, format);
            });
        }
        refused(Reason::Samples, |gl| {
            gl.answer("texture_int", 40, TEXTURE_SAMPLES, 6);
        });
        refused(Reason::Samples, |gl| {
            gl.add_extension("GL_NV_texture_multisample");
            gl.answer("texture_int", 40, TEXTURE_SAMPLES, 4);
            gl.answer("texture_int", 40, TEXTURE_COLOR_SAMPLES_NV, 2);
        });
        refused(Reason::ClipDistances, |gl| {
            gl.set_int(MAX_CLIP_DISTANCES, 33);
        });
    }

    #[test]
    fn conditional_rendering_is_refused_while_active_or_unknown() {
        for (active, unknown, expected) in [
            (true, false, Reason::ConditionalRender),
            (false, true, Reason::ConditionalRenderUnknown),
        ] {
            let gl = good();
            let result = run_with(&gl, ConditionalRender { active, unknown });
            assert_eq!(result.err().map(|skip| skip.reason), Some(expected));
            assert_eq!(gl.writes(), 0);
        }
    }

    #[test]
    fn an_open_time_elapsed_query_is_allowed_and_reported() {
        let gl = good();
        gl.answer("query", TIME_ELAPSED, 0, 5);
        assert!(run(&gl).expect("allowed").host_timer_open);
    }

    #[test]
    fn a_vendor_state_is_looked_at_only_where_the_driver_has_it() {
        for state in &VENDOR_STATES {
            let gl = good();
            gl.add_extension(state.extension);
            // The initial values of the states that are not simple switches.
            gl.set_int(0x8F13, 0x8F11);
            for i in 0..4 {
                gl.set_int(0x9358 + i, 0x9350 + 2 * i as i32);
            }
            assert_eq!(reason(&gl), None, "{} at rest", state.extension);

            gl.answer("enabled", state.value, 0, 1);
            gl.set_int(state.value, 0x7777);
            gl.answer("w_scale", 0, 0, 0.5f32.to_bits() as i32);
            assert_eq!(
                reason(&gl),
                Some(Reason::VendorState),
                "{} {:#x}",
                state.extension,
                state.value
            );
        }

        let gl = good();
        for state in &VENDOR_STATES {
            gl.answer("enabled", state.value, 0, 1);
        }
        assert_eq!(reason(&gl), None, "no such extension");
    }

    /// Whether scaling is on cannot be asked, so it does not matter.
    #[test]
    fn w_scaling_is_refused_unless_both_coefficients_are_zero() {
        for (x, y, accepted) in [
            (0.0, 0.0, true),
            (-0.0, 0.0, true),
            (0.25, 0.0, false),
            (0.0, -0.25, false),
            (f32::NAN, 0.0, false),
            (0.0, f32::NAN, false),
        ] {
            let gl = good();
            gl.add_extension("GL_NV_clip_space_w_scaling");
            gl.answer("w_scale", 0, 0, x.to_bits() as i32);
            gl.answer("w_scale", 0, 1, y.to_bits() as i32);
            let expected = (!accepted).then_some(Reason::VendorState);
            assert_eq!(reason(&gl), expected, "{x} {y}");
            assert_eq!(gl.errors(), 0);
        }
    }

    #[test]
    fn ordinary_multisampled_textures_pass_with_the_nvidia_extension() {
        for color_samples in [0, 4] {
            let gl = good();
            gl.add_extension("GL_NV_texture_multisample");
            gl.answer("texture_int", 40, TEXTURE_SAMPLES, 4);
            gl.answer("texture_int", 40, TEXTURE_COLOR_SAMPLES_NV, color_samples);
            assert_eq!(run(&gl).expect("passes").scene.samples, 4);
        }
    }

    #[test]
    fn renderbuffers_pass_unless_they_store_fewer_samples() {
        let gl = good();
        let kind = RENDERBUFFER as i32;
        gl.answer(
            "attachment",
            COLOR_ATTACHMENT0,
            ATTACHMENT_OBJECT_TYPE,
            kind,
        );
        assert_eq!(reason(&gl), Some(Reason::DeletedImage));
        gl.answer("is_renderbuffer", 40, 0, 1);
        for (name, value) in [
            (RENDERBUFFER_WIDTH, 64),
            (RENDERBUFFER_HEIGHT, 64),
            (RENDERBUFFER_SAMPLES, 4),
            (RENDERBUFFER_INTERNAL_FORMAT, 0x8C43),
            (RENDERBUFFER_COLOR_SAMPLES_NV, 2),
            (RENDERBUFFER_STORAGE_SAMPLES_AMD, 2),
        ] {
            gl.answer("renderbuffer_int", 40, name, value);
        }
        let scene = run(&gl).expect("passes").scene;
        assert_eq!(scene.image, SceneImage::Renderbuffer(40));
        assert_eq!((scene.samples, scene.copy_format), (4, 0x8058));
        for extension in [
            "GL_NV_framebuffer_multisample_coverage",
            "GL_AMD_framebuffer_multisample_advanced",
        ] {
            let copy = MockGl::new(true);
            copy.copy_state_from(&gl);
            copy.add_extension(extension);
            assert_eq!(reason(&copy), Some(Reason::Samples), "{extension}");
        }
    }

    #[test]
    fn only_a_unit_without_any_binding_is_used() {
        let gl = good();
        gl.answer("texture", TEXTURE_2D, TEXTURE0 + 31, 1);
        gl.answer("texture", TEXTURE_2D_MULTISAMPLE, TEXTURE0 + 30, 1);
        gl.answer("sampler", 0, TEXTURE0 + 29, 1);
        assert_eq!(run(&gl).expect("unit 28").texture_unit, 28);
        for unit in 32 - TEXTURE_UNITS_TRIED..29 {
            gl.answer("texture", TEXTURE_2D, TEXTURE0 + unit, 1);
        }
        assert_eq!(reason(&gl), Some(Reason::NoFreeTextureUnit));
    }

    #[test]
    fn the_profile_decides_which_state_is_queried() {
        let read = |mask, flags, extension: bool| {
            let gl = good();
            gl.set_int(CONTEXT_PROFILE_MASK, mask);
            gl.set_int(CONTEXT_FLAGS, flags);
            if extension {
                gl.add_extension("GL_ARB_compatibility");
            }
            Context::read(&gl).expect("known").profile.compatibility
        };
        assert!(read(2, 0, false));
        assert!(!read(2, 1, false), "forward-compatible");
        assert!(!read(1, 0, true));
        assert!(read(0, 0, true));
        assert!(!read(0, 0, false));

        let core = MockGl::new(false);
        core.copy_state_from(&good());
        core.set_int(CONTEXT_PROFILE_MASK, 1);
        assert_eq!(reason(&core), None);
        assert_eq!(core.errors(), 0, "a compatibility-only query in Core");
    }

    #[test]
    fn reasons_have_distinct_names() {
        for (i, reason) in Reason::ALL.iter().enumerate() {
            assert_eq!(*reason as usize, i);
            let same = Reason::ALL.iter().filter(|r| r.text() == reason.text());
            assert_eq!(same.count(), 1);
        }
    }
}
