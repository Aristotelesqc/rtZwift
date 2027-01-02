//! `GLStateGuard` (ADR 0003 §1): a known OpenGL state for a pass, and the
//! host's state again afterwards, even if the pass panics.
//!
//! A pass may depend on or change a state only if this file covers it. To cover
//! another one, add it here and to the hostile state of `scripts/test_gl_proof.py`.

use super::faults;
use super::gl::*;

/// A capability that the guard sets, and where it exists.
struct Capability {
    name: &'static str,
    value: u32,
    on: bool,
    compatibility_only: bool,
}

const fn off(name: &'static str, value: u32) -> Capability {
    Capability {
        name,
        value,
        on: false,
        compatibility_only: false,
    }
}

const fn compatibility_off(name: &'static str, value: u32) -> Capability {
    Capability {
        compatibility_only: true,
        ..off(name, value)
    }
}

static CAPABILITIES: [Capability; 19] = [
    off("depth_test", 0x0B71),
    off("stencil_test", 0x0B90),
    off("cull_face", 0x0B44),
    off("color_logic_op", 0x0BF2),
    off("rasterizer_discard", 0x8C89),
    off("depth_clamp", 0x864F),
    off("primitive_restart", 0x8F9D),
    off("primitive_restart_fixed_index", 0x8D69),
    off("dither", 0x0BD0),
    off("polygon_smooth", 0x0B41),
    Capability {
        on: true,
        ..off("multisample", 0x809D)
    },
    off("sample_mask", 0x8E51),
    off("sample_coverage", 0x80A0),
    off("sample_alpha_to_coverage", 0x809E),
    off("sample_alpha_to_one", 0x809F),
    off("sample_shading", 0x8C36),
    off("framebuffer_srgb", 0x8DB9),
    compatibility_off("alpha_test", 0x0BC0),
    compatibility_off("polygon_stipple", 0x0B42),
];

/// One bit each in [`Saved::clip_distances`]. OpenGL 4.5 drivers have 8.
pub const MAX_CLIP_DISTANCES_COVERED: u32 = 32;

/// The proxy's own objects, and the size of the scene.
#[derive(Debug, Clone, Copy)]
pub struct PassSetup {
    pub draw_framebuffer: u32,
    pub read_framebuffer: u32,
    pub program: u32,
    pub vertex_array: u32,
    /// A unit that `checks::find_texture_unit` found.
    pub texture_unit: u32,
    pub size: Size,
    /// `GL_COLOR_WRITEMASK` of draw buffer 0.
    pub color_mask: [bool; 4],
}

/// Which states exist in this context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    pub compatibility: bool,
    pub clip_distances: u32,
}

struct Saved {
    draw_framebuffer: u32,
    read_framebuffer: u32,
    program: u32,
    vertex_array: u32,
    active_texture: u32,
    viewport: [f32; 4],
    color_mask: [bool; 4],
    scissor_test: bool,
    blend: bool,
    /// One bit per entry of [`CAPABILITIES`].
    capabilities: u32,
    /// One bit per user clip distance.
    clip_distances: u32,
    polygon_mode: [i32; 2],
    clip_control: [i32; 2],
    clamp_fragment_color: i32,
}

impl Saved {
    fn read(gl: &impl Gl, profile: Profile) -> Self {
        let bits = |count, is_on: &dyn Fn(usize) -> bool| {
            (0..count).fold(0, |bits, i| bits | u32::from(is_on(i)) << i)
        };
        Self {
            draw_framebuffer: gl.int(DRAW_FRAMEBUFFER_BINDING) as u32,
            read_framebuffer: gl.int(READ_FRAMEBUFFER_BINDING) as u32,
            program: gl.int(CURRENT_PROGRAM) as u32,
            vertex_array: gl.int(VERTEX_ARRAY_BINDING) as u32,
            active_texture: gl.int(ACTIVE_TEXTURE) as u32,
            viewport: gl.viewport0(),
            color_mask: gl.color_mask0(),
            scissor_test: gl.is_enabled_at(SCISSOR_TEST, 0),
            blend: gl.is_enabled_at(BLEND, 0),
            capabilities: bits(CAPABILITIES.len(), &|i| {
                let capability = &CAPABILITIES[i];
                (profile.compatibility || !capability.compatibility_only)
                    && gl.is_enabled(capability.value)
            }),
            clip_distances: bits(profile.clip_distances as usize, &|i| {
                gl.is_enabled(CLIP_DISTANCE0 + i as u32)
            }),
            polygon_mode: gl.int_pair(POLYGON_MODE),
            clip_control: [gl.int(CLIP_ORIGIN), gl.int(CLIP_DEPTH_MODE)],
            clamp_fragment_color: if profile.compatibility {
                gl.int(CLAMP_FRAGMENT_COLOR)
            } else {
                0
            },
        }
    }
}

pub struct GlStateGuard<'a, G: Gl> {
    gl: &'a G,
    profile: Profile,
    setup: PassSetup,
    saved: Saved,
}

impl<'a, G: Gl> GlStateGuard<'a, G> {
    /// Saves everything first. The guard exists before the first state write, so
    /// a panic during this call restores the state too.
    pub fn enter(gl: &'a G, profile: Profile, setup: PassSetup) -> Self {
        let guard = Self {
            gl,
            profile,
            setup,
            saved: Saved::read(gl, profile),
        };
        guard.set_baseline();
        guard
    }

    fn set_baseline(&self) {
        let (gl, setup, saved) = (self.gl, &self.setup, &self.saved);
        gl.bind_framebuffer(DRAW_FRAMEBUFFER, setup.draw_framebuffer);
        gl.bind_framebuffer(READ_FRAMEBUFFER, setup.read_framebuffer);
        gl.use_program(setup.program);
        gl.bind_vertex_array(setup.vertex_array);
        gl.set_active_texture(TEXTURE0 + setup.texture_unit);
        if faults::sets("viewport") {
            let Size { width, height } = setup.size;
            gl.set_viewport0([0.0, 0.0, width as f32, height as f32]);
        }
        if faults::sets("color_mask") {
            gl.set_color_mask0(setup.color_mask);
        }
        if saved.scissor_test && faults::sets("scissor_test") {
            gl.set_enabled_at(SCISSOR_TEST, 0, false);
        }
        if saved.blend && faults::sets("blend") {
            gl.set_enabled_at(BLEND, 0, false);
        }
        self.for_changed_capabilities(|capability| {
            if faults::sets(capability.name) {
                gl.set_enabled(capability.value, capability.on);
            }
        });
        if faults::sets("clip_distances") {
            self.for_enabled_clip_distances(|distance| gl.set_enabled(distance, false));
        }
        if saved.polygon_mode != [FILL; 2] && faults::sets("polygon_mode") {
            gl.set_polygon_mode(FRONT_AND_BACK, FILL);
        }
        if saved.clip_control != CLIP_CONTROL && faults::sets("clip_control") {
            gl.set_clip_control(CLIP_CONTROL[0], CLIP_CONTROL[1]);
        }
        if saved.clamp_fragment_color != 0 && faults::sets("clamp_fragment_color") {
            gl.set_clamp_fragment_color(0);
        }
    }

    /// Binds `texture` to the free unit. The guard binds 0 again at the end.
    pub fn bind_texture(&self, target: u32, texture: u32) {
        debug_assert!(matches!(target, TEXTURE_2D | TEXTURE_2D_MULTISAMPLE));
        self.gl.bind_texture(target, texture);
    }

    pub fn bind_draw_framebuffer(&self, framebuffer: u32) {
        self.gl.bind_framebuffer(DRAW_FRAMEBUFFER, framebuffer);
    }

    /// The capabilities whose host value differs from the baseline.
    fn for_changed_capabilities(&self, mut visit: impl FnMut(&Capability)) {
        for (i, capability) in CAPABILITIES.iter().enumerate() {
            let exists = self.profile.compatibility || !capability.compatibility_only;
            let was_on = self.saved.capabilities >> i & 1 == 1;
            if exists && was_on != capability.on {
                visit(capability);
            }
        }
    }

    fn for_enabled_clip_distances(&self, mut visit: impl FnMut(u32)) {
        for i in 0..self.profile.clip_distances {
            if self.saved.clip_distances >> i & 1 == 1 {
                visit(CLIP_DISTANCE0 + i);
            }
        }
    }
}

const CLIP_CONTROL: [i32; 2] = [LOWER_LEFT, NEGATIVE_ONE_TO_ONE];

/// Never panics, because a second panic would abort the host: no allocation, no
/// `unwrap`, no unchecked index.
impl<G: Gl> Drop for GlStateGuard<'_, G> {
    fn drop(&mut self) {
        let (gl, saved) = (self.gl, &self.saved);
        // The unit had nothing bound to it. 0 can always be restored exactly.
        if faults::restores("texture") {
            gl.set_active_texture(TEXTURE0 + self.setup.texture_unit);
            gl.bind_texture(TEXTURE_2D, 0);
            gl.bind_texture(TEXTURE_2D_MULTISAMPLE, 0);
        }
        if faults::restores("active_texture") {
            gl.set_active_texture(saved.active_texture);
        }
        if faults::restores("draw_framebuffer") {
            gl.bind_framebuffer(DRAW_FRAMEBUFFER, saved.draw_framebuffer);
        }
        if faults::restores("read_framebuffer") {
            gl.bind_framebuffer(READ_FRAMEBUFFER, saved.read_framebuffer);
        }
        if faults::restores("program") {
            gl.use_program(saved.program);
        }
        if faults::restores("vertex_array") {
            gl.bind_vertex_array(saved.vertex_array);
        }
        if faults::restores("viewport") {
            gl.set_viewport0(saved.viewport);
        }
        if faults::restores("color_mask") {
            gl.set_color_mask0(saved.color_mask);
        }
        if saved.scissor_test && faults::restores("scissor_test") {
            gl.set_enabled_at(SCISSOR_TEST, 0, true);
        }
        if saved.blend && faults::restores("blend") {
            gl.set_enabled_at(BLEND, 0, true);
        }
        self.for_changed_capabilities(|capability| {
            if faults::restores(capability.name) {
                gl.set_enabled(capability.value, !capability.on);
            }
        });
        if faults::restores("clip_distances") {
            self.for_enabled_clip_distances(|distance| gl.set_enabled(distance, true));
        }
        if saved.polygon_mode != [FILL; 2] && faults::restores("polygon_mode") {
            // The Core profile accepts only both faces at once, and has only one
            // value for both.
            if self.profile.compatibility {
                gl.set_polygon_mode(FRONT, saved.polygon_mode[0]);
                gl.set_polygon_mode(BACK, saved.polygon_mode[1]);
            } else {
                gl.set_polygon_mode(FRONT_AND_BACK, saved.polygon_mode[0]);
            }
        }
        if saved.clip_control != CLIP_CONTROL && faults::restores("clip_control") {
            gl.set_clip_control(saved.clip_control[0], saved.clip_control[1]);
        }
        if saved.clamp_fragment_color != 0 && faults::restores("clamp_fragment_color") {
            gl.set_clamp_fragment_color(saved.clamp_fragment_color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::mock::MockGl;
    use super::*;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    const COMPATIBILITY: Profile = Profile {
        compatibility: true,
        clip_distances: 8,
    };
    const CORE: Profile = Profile {
        compatibility: false,
        ..COMPATIBILITY
    };
    const SETUP: PassSetup = PassSetup {
        draw_framebuffer: 901,
        read_framebuffer: 902,
        program: 903,
        vertex_array: 904,
        texture_unit: 7,
        size: Size {
            width: 64,
            height: 32,
        },
        color_mask: [true, true, true, false],
    };

    #[test]
    fn sets_the_baseline_and_restores_a_hostile_state() {
        for profile in [COMPATIBILITY, CORE] {
            let gl = MockGl::hostile(profile.compatibility);
            let before = gl.state();
            {
                let guard = GlStateGuard::enter(&gl, profile, SETUP);
                guard.bind_texture(TEXTURE_2D, 905);
                for capability in &CAPABILITIES {
                    if profile.compatibility || !capability.compatibility_only {
                        let on = gl.is_enabled(capability.value);
                        assert_eq!(on, capability.on, "{}", capability.name);
                    }
                }
                for i in 0..8 {
                    assert!(!gl.is_enabled(CLIP_DISTANCE0 + i));
                }
                assert!(!gl.is_enabled_at(BLEND, 0) && !gl.is_enabled_at(SCISSOR_TEST, 0));
                assert!(gl.is_enabled_at(BLEND, 1) && gl.is_enabled_at(SCISSOR_TEST, 1));
                assert_eq!(gl.viewport0(), [0.0, 0.0, 64.0, 32.0]);
                assert_eq!(gl.color_mask0(), SETUP.color_mask);
                assert_eq!(gl.int_pair(POLYGON_MODE), [FILL; 2]);
                assert_eq!(gl.int(CLIP_ORIGIN), LOWER_LEFT);
                assert_eq!(gl.int(CLIP_DEPTH_MODE), NEGATIVE_ONE_TO_ONE);
                assert_eq!(gl.int(CURRENT_PROGRAM), 903);
                assert_eq!(gl.int(DRAW_FRAMEBUFFER_BINDING), 901);
                assert_eq!(gl.int(READ_FRAMEBUFFER_BINDING), 902);
                assert_eq!(gl.int(VERTEX_ARRAY_BINDING), 904);
                assert_ne!(gl.state(), before);
            }
            assert_eq!(gl.state(), before);
            assert_eq!(gl.errors(), 0);
        }
    }

    #[test]
    fn restores_an_ordinary_state_too() {
        let gl = MockGl::new(true);
        let before = gl.state();
        drop(GlStateGuard::enter(&gl, COMPATIBILITY, SETUP));
        assert_eq!(gl.state(), before);
    }

    /// A panic at any state write, including during `enter`, restores the state.
    #[test]
    fn restores_when_any_step_panics() {
        let quiet = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let mut panics = 0;
        for write in 0.. {
            let gl = MockGl::hostile(true);
            let before = gl.state();
            gl.panic_at_write(write);
            let result = catch_unwind(AssertUnwindSafe(|| {
                let guard = GlStateGuard::enter(&gl, COMPATIBILITY, SETUP);
                guard.bind_texture(TEXTURE_2D, 905);
                guard.bind_draw_framebuffer(906);
                gl.panic_now_if_still_armed();
            }));
            assert!(result.is_err());
            assert_eq!(gl.state(), before, "panic at write {write}");
            panics += 1;
            if gl.panicked_at_the_end() {
                break;
            }
        }
        std::panic::set_hook(quiet);
        assert!(panics > 30, "only {panics} steps");
    }

    #[test]
    fn never_queries_compatibility_state_in_a_core_context() {
        // The mock counts an error for each such query.
        let gl = MockGl::hostile(false);
        drop(GlStateGuard::enter(&gl, CORE, SETUP));
        assert_eq!(gl.errors(), 0);
    }
}
