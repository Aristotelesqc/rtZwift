//! An OpenGL that only remembers state. It proves the proxy's own logic, not how
//! a driver behaves: that is the job of `scripts/test_gl_proof.py`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use super::gl::*;

type Key = (&'static str, u32, u32);

#[derive(Debug)]
pub struct MockGl {
    pub compatibility: bool,
    state: RefCell<BTreeMap<Key, i64>>,
    extensions: RefCell<Vec<&'static str>>,
    pub version: Cell<&'static str>,
    writes: Cell<u32>,
    errors: Cell<u32>,
    panic_at: Cell<Option<u32>>,
}

const ALPHA_TEST: u32 = 0x0BC0;
const POLYGON_STIPPLE: u32 = 0x0B42;

impl MockGl {
    /// A context as it starts.
    pub fn new(compatibility: bool) -> Self {
        let gl = Self {
            compatibility,
            state: RefCell::default(),
            extensions: RefCell::default(),
            version: Cell::new("4.6.0 mock"),
            writes: Cell::new(0),
            errors: Cell::new(0),
            panic_at: Cell::new(None),
        };
        for (name, value) in [
            (MAJOR_VERSION, 4),
            (MINOR_VERSION, 6),
            (CONTEXT_FLAGS, 0),
            (CONTEXT_PROFILE_MASK, if compatibility { 2 } else { 1 }),
            (ACTIVE_TEXTURE, TEXTURE0 as i32),
            (MAX_COMBINED_TEXTURE_IMAGE_UNITS, 32),
            (MAX_CLIP_DISTANCES, 8),
            (MAX_VERTEX_STREAMS, 4),
            (MAX_DRAW_BUFFERS, 8),
            (CLIP_ORIGIN, LOWER_LEFT),
            (CLIP_DEPTH_MODE, NEGATIVE_ONE_TO_ONE),
            (RENDER_MODE, RENDER),
        ] {
            gl.set_int(name, value);
        }
        for face in 0..2 {
            gl.put(("int", POLYGON_MODE, face), FILL.into());
        }
        for i in 0..4 {
            gl.put(("mask", 0, i), 1);
        }
        gl.put(("enabled", 0x809D, 0), 1);
        gl
    }

    /// Every state that the guard covers, different from its baseline.
    pub fn hostile(compatibility: bool) -> Self {
        let gl = Self::new(compatibility);
        for capability in [
            0x0B71, 0x0B90, 0x0B44, 0x0BF2, 0x8C89, 0x864F, 0x8F9D, 0x8D69, 0x0BD0, 0x0B41, 0x8E51,
            0x80A0, 0x809E, 0x809F, 0x8C36, 0x8DB9,
        ] {
            gl.put(("enabled", capability, 0), 1);
        }
        gl.put(("enabled", 0x809D, 0), 0);
        for i in 0..8 {
            gl.put(("enabled", CLIP_DISTANCE0 + i, 0), i64::from(i % 2));
        }
        for index in 0..2 {
            gl.put(("enabled", BLEND, index), 1);
            gl.put(("enabled", SCISSOR_TEST, index), 1);
        }
        for i in 0..4 {
            gl.put(("viewport", 0, i), f32::to_bits(3.5 + i as f32).into());
            gl.put(("mask", 0, i), i64::from(i == 3));
        }
        for (face, mode) in [(0, 0x1B01), (1, 0x1B00)] {
            let mode = if compatibility { mode } else { 0x1B01 };
            gl.put(("int", POLYGON_MODE, face), mode);
        }
        for (name, value) in [
            (DRAW_FRAMEBUFFER_BINDING, 11),
            (READ_FRAMEBUFFER_BINDING, 12),
            (CURRENT_PROGRAM, 13),
            (VERTEX_ARRAY_BINDING, 14),
            (ACTIVE_TEXTURE, TEXTURE0 as i32 + 5),
            (CLIP_ORIGIN, 0x8CA2),
            (CLIP_DEPTH_MODE, 0x935F),
        ] {
            gl.set_int(name, value);
        }
        if compatibility {
            gl.put(("enabled", ALPHA_TEST, 0), 1);
            gl.put(("enabled", POLYGON_STIPPLE, 0), 1);
            gl.set_int(CLAMP_FRAGMENT_COLOR, 0x891D);
        }
        gl
    }

    pub fn set_int(&self, name: u32, value: i32) {
        self.put(("int", name, 0), value.into());
    }

    /// Any other answer: an object, a query, an attachment.
    pub fn answer(&self, kind: &'static str, object: u32, name: u32, value: i32) {
        self.put((kind, object, name), value.into());
    }

    pub fn add_extension(&self, name: &'static str) {
        self.extensions.borrow_mut().push(name);
    }

    pub fn copy_state_from(&self, other: &Self) {
        self.state.replace(other.state.borrow().clone());
    }

    /// Everything that is not 0.
    pub fn state(&self) -> BTreeMap<Key, i64> {
        let mut state = self.state.borrow().clone();
        state.retain(|_, value| *value != 0);
        state
    }

    /// State writes other than those of the test itself.
    pub fn writes(&self) -> u32 {
        self.writes.get()
    }

    pub fn errors(&self) -> u32 {
        self.errors.get()
    }

    /// The state write number `write` takes effect, then panics.
    pub fn panic_at_write(&self, write: u32) {
        self.panic_at.set(Some(write));
    }

    pub fn panic_now_if_still_armed(&self) {
        if self.panic_at.get().is_some() {
            self.panic_at.set(Some(u32::MAX));
            panic!("after the last write");
        }
    }

    pub fn panicked_at_the_end(&self) -> bool {
        self.panic_at.get() == Some(u32::MAX)
    }

    fn get(&self, key: Key) -> i64 {
        self.state.borrow().get(&key).copied().unwrap_or(0)
    }

    fn put(&self, key: Key, value: i64) {
        self.state.borrow_mut().insert(key, value);
    }

    fn write(&self, key: Key, value: i64) {
        self.put(key, value);
        let count = self.writes.get();
        self.writes.set(count + 1);
        if self.panic_at.get() == Some(count) {
            self.panic_at.set(None);
            panic!("at a state write");
        }
    }

    fn refuse_in_core(&self, name: u32) {
        let compatibility_only = [
            LIST_INDEX,
            RENDER_MODE,
            CLAMP_FRAGMENT_COLOR,
            ALPHA_TEST,
            POLYGON_STIPPLE,
        ];
        if !self.compatibility && compatibility_only.contains(&name) {
            self.errors.set(self.errors.get() + 1);
        }
    }
}

impl Gl for MockGl {
    fn version_text(&self) -> String {
        self.version.get().to_owned()
    }

    fn has_extension(&self, name: &str) -> bool {
        self.extensions.borrow().contains(&name)
    }

    fn int(&self, name: u32) -> i32 {
        self.int_at(name, 0)
    }

    fn int_pair(&self, name: u32) -> [i32; 2] {
        [self.int_at(name, 0), self.int_at(name, 1)]
    }

    fn int_at(&self, name: u32, index: u32) -> i32 {
        self.refuse_in_core(name);
        let unit = self.get(("int", ACTIVE_TEXTURE, 0)) as u32;
        match name {
            TEXTURE_BINDING_2D => self.get(("texture", TEXTURE_2D, unit)) as i32,
            TEXTURE_BINDING_2D_MULTISAMPLE => {
                self.get(("texture", TEXTURE_2D_MULTISAMPLE, unit)) as i32
            }
            SAMPLER_BINDING => self.get(("sampler", 0, unit)) as i32,
            _ => self.get(("int", name, index)) as i32,
        }
    }

    fn is_enabled(&self, capability: u32) -> bool {
        self.refuse_in_core(capability);
        self.is_enabled_at(capability, 0)
    }

    fn is_enabled_at(&self, capability: u32, index: u32) -> bool {
        self.get(("enabled", capability, index)) != 0
    }

    fn set_enabled(&self, capability: u32, on: bool) {
        self.refuse_in_core(capability);
        self.write(("enabled", capability, 0), on.into());
    }

    fn set_enabled_at(&self, capability: u32, index: u32, on: bool) {
        self.write(("enabled", capability, index), on.into());
    }

    fn viewport0(&self) -> [f32; 4] {
        [0, 1, 2, 3].map(|i| f32::from_bits(self.get(("viewport", 0, i)) as u32))
    }

    fn w_scale0(&self) -> [f32; 2] {
        assert!(self.has_extension("GL_NV_clip_space_w_scaling"));
        [0, 1].map(|i| f32::from_bits(self.get(("w_scale", 0, i)) as u32))
    }

    fn set_viewport0(&self, viewport: [f32; 4]) {
        for (i, value) in (1..).zip(&viewport[1..]) {
            self.put(("viewport", 0, i), value.to_bits().into());
        }
        self.write(("viewport", 0, 0), viewport[0].to_bits().into());
    }

    fn color_mask0(&self) -> [bool; 4] {
        [0, 1, 2, 3].map(|i| self.get(("mask", 0, i)) != 0)
    }

    fn set_color_mask0(&self, mask: [bool; 4]) {
        for (i, on) in (1..).zip(&mask[1..]) {
            self.put(("mask", 0, i), (*on).into());
        }
        self.write(("mask", 0, 0), mask[0].into());
    }

    fn set_polygon_mode(&self, face: u32, mode: i32) {
        if !self.compatibility && face != FRONT_AND_BACK {
            self.errors.set(self.errors.get() + 1);
        }
        if face != BACK {
            self.put(("int", POLYGON_MODE, 0), mode.into());
        }
        if face != FRONT {
            self.put(("int", POLYGON_MODE, 1), mode.into());
        }
        let front = self.get(("int", POLYGON_MODE, 0));
        self.write(("int", POLYGON_MODE, 0), front);
    }

    fn set_clip_control(&self, origin: i32, depth_mode: i32) {
        self.put(("int", CLIP_ORIGIN, 0), origin.into());
        self.write(("int", CLIP_DEPTH_MODE, 0), depth_mode.into());
    }

    fn set_clamp_fragment_color(&self, clamp: i32) {
        self.refuse_in_core(CLAMP_FRAGMENT_COLOR);
        self.write(("int", CLAMP_FRAGMENT_COLOR, 0), clamp.into());
    }

    fn bind_framebuffer(&self, target: u32, framebuffer: u32) {
        let name = if target == DRAW_FRAMEBUFFER {
            DRAW_FRAMEBUFFER_BINDING
        } else {
            READ_FRAMEBUFFER_BINDING
        };
        self.write(("int", name, 0), framebuffer.into());
    }

    fn use_program(&self, program: u32) {
        self.write(("int", CURRENT_PROGRAM, 0), program.into());
    }

    fn bind_vertex_array(&self, vertex_array: u32) {
        self.write(("int", VERTEX_ARRAY_BINDING, 0), vertex_array.into());
    }

    fn set_active_texture(&self, texture: u32) {
        self.write(("int", ACTIVE_TEXTURE, 0), texture.into());
    }

    fn bind_texture(&self, target: u32, texture: u32) {
        let unit = self.get(("int", ACTIVE_TEXTURE, 0)) as u32;
        self.write(("texture", target, unit), texture.into());
    }

    fn bind_sampler(&self, unit: u32, sampler: u32) {
        self.write(("sampler", 0, TEXTURE0 + unit), sampler.into());
    }

    fn current_query(&self, target: u32, stream: u32) -> i32 {
        self.get(("query", target, stream)) as i32
    }

    fn program_resources(&self, program: u32, interface: u32) -> i32 {
        self.get(("resources", program, interface)) as i32
    }

    fn pipeline_int(&self, pipeline: u32, name: u32) -> i32 {
        self.get(("pipeline", pipeline, name)) as i32
    }

    fn program_int(&self, program: u32, name: u32) -> i32 {
        self.get(("program", program, name)) as i32
    }

    fn draw_framebuffer_status(&self) -> u32 {
        self.get(("status", 0, 0)) as u32
    }

    fn attachment_int(&self, attachment: u32, name: u32) -> i32 {
        self.get(("attachment", attachment, name)) as i32
    }

    fn is_texture(&self, texture: u32) -> bool {
        self.get(("is_texture", texture, 0)) != 0
    }

    fn is_renderbuffer(&self, renderbuffer: u32) -> bool {
        self.get(("is_renderbuffer", renderbuffer, 0)) != 0
    }

    fn is_buffer(&self, buffer: u32) -> bool {
        self.get(("is_buffer", buffer, 0)) != 0
    }

    fn texture_level_int(&self, texture: u32, name: u32) -> i32 {
        self.get(("texture_int", texture, name)) as i32
    }

    fn renderbuffer_int(&self, renderbuffer: u32, name: u32) -> i32 {
        self.get(("renderbuffer_int", renderbuffer, name)) as i32
    }

    fn supports_samples(&self, _format: u32, samples: i32) -> bool {
        [2, 4, 8].contains(&samples)
    }
}
