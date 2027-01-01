//! The OpenGL calls that a pass needs, with plain arguments, so that the guard
//! and the checks can run on a mock.
//!
//! [`RealGl`] calls the driver directly. It never enters the proxy's own hooks.

use core::ffi::CStr;

pub const NONE: u32 = 0;
pub const FRONT: u32 = 0x0404;
pub const BACK: u32 = 0x0405;
pub const FRONT_AND_BACK: u32 = 0x0408;
pub const TRIANGLES: u32 = 0x0004;
pub const FILL: i32 = 0x1B02;
pub const RENDER: i32 = 0x1C00;
pub const NEAREST: u32 = 0x2600;
pub const COLOR_BUFFER_BIT: u32 = 0x4000;
pub const LOWER_LEFT: i32 = 0x8CA1;
pub const NEGATIVE_ONE_TO_ONE: i32 = 0x935E;

pub const VERSION: u32 = 0x1F02;
pub const EXTENSIONS: u32 = 0x1F03;
pub const NUM_EXTENSIONS: u32 = 0x821D;
pub const MAJOR_VERSION: u32 = 0x821B;
pub const MINOR_VERSION: u32 = 0x821C;
pub const CONTEXT_FLAGS: u32 = 0x821E;
pub const CONTEXT_PROFILE_MASK: u32 = 0x9126;

pub const DRAW_FRAMEBUFFER: u32 = 0x8CA9;
pub const READ_FRAMEBUFFER: u32 = 0x8CA8;
pub const DRAW_FRAMEBUFFER_BINDING: u32 = 0x8CA6;
pub const READ_FRAMEBUFFER_BINDING: u32 = 0x8CAA;
pub const FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
pub const DRAW_BUFFER0: u32 = 0x8825;
pub const MAX_DRAW_BUFFERS: u32 = 0x8824;
pub const COLOR_ATTACHMENT0: u32 = 0x8CE0;
pub const COLOR_ATTACHMENT31: u32 = 0x8CFF;
pub const ATTACHMENT_OBJECT_TYPE: u32 = 0x8CD0;
pub const ATTACHMENT_OBJECT_NAME: u32 = 0x8CD1;
pub const ATTACHMENT_TEXTURE_LEVEL: u32 = 0x8CD2;
pub const PROGRAM_PIPELINE_BINDING: u32 = 0x825A;
pub const ACTIVE_RESOURCES: u32 = 0x92F5;
pub const TEXTURE_COLOR_SAMPLES_NV: u32 = 0x9046;
pub const ATTACHMENT_LAYERED: u32 = 0x8DA7;
pub const ATTACHMENT_CUBE_MAP_FACE: u32 = 0x8CD3;

pub const CURRENT_PROGRAM: u32 = 0x8B8D;
pub const DELETE_STATUS: u32 = 0x8B80;
pub const LINK_STATUS: u32 = 0x8B82;
pub const VERTEX_ARRAY_BINDING: u32 = 0x85B5;

pub const TEXTURE: i32 = 0x1702;
pub const TEXTURE0: u32 = 0x84C0;
pub const ACTIVE_TEXTURE: u32 = 0x84E0;
pub const MAX_COMBINED_TEXTURE_IMAGE_UNITS: u32 = 0x8B4D;
pub const TEXTURE_2D: u32 = 0x0DE1;
pub const TEXTURE_2D_MULTISAMPLE: u32 = 0x9100;
pub const TEXTURE_BINDING_2D: u32 = 0x8069;
pub const TEXTURE_BINDING_2D_MULTISAMPLE: u32 = 0x9104;
pub const SAMPLER_BINDING: u32 = 0x8919;
pub const TEXTURE_WIDTH: u32 = 0x1000;
pub const TEXTURE_HEIGHT: u32 = 0x1001;
pub const TEXTURE_INTERNAL_FORMAT: u32 = 0x1003;
pub const TEXTURE_SAMPLES: u32 = 0x9106;
pub const TEXTURE_MIN_FILTER: u32 = 0x2801;
pub const TEXTURE_MAG_FILTER: u32 = 0x2800;

pub const RENDERBUFFER: u32 = 0x8D41;
pub const RENDERBUFFER_WIDTH: u32 = 0x8D42;
pub const RENDERBUFFER_HEIGHT: u32 = 0x8D43;
pub const RENDERBUFFER_INTERNAL_FORMAT: u32 = 0x8D44;
pub const RENDERBUFFER_SAMPLES: u32 = 0x8CAB;
/// `NV_framebuffer_multisample_coverage`.
pub const RENDERBUFFER_COLOR_SAMPLES_NV: u32 = 0x8E10;
/// `AMD_framebuffer_multisample_advanced`.
pub const RENDERBUFFER_STORAGE_SAMPLES_AMD: u32 = 0x91B2;

pub const SCISSOR_TEST: u32 = 0x0C11;
pub const BLEND: u32 = 0x0BE2;
pub const VIEWPORT: u32 = 0x0BA2;
pub const COLOR_WRITEMASK: u32 = 0x0C23;
pub const POLYGON_MODE: u32 = 0x0B40;
pub const CLIP_ORIGIN: u32 = 0x935C;
pub const CLIP_DEPTH_MODE: u32 = 0x935D;
pub const CLAMP_FRAGMENT_COLOR: u32 = 0x891B;
pub const CLIP_DISTANCE0: u32 = 0x3000;
pub const MAX_CLIP_DISTANCES: u32 = 0x0D32;

pub const LIST_INDEX: u32 = 0x0B33;
pub const RENDER_MODE: u32 = 0x0C40;
pub const TRANSFORM_FEEDBACK_ACTIVE: u32 = 0x8E24;
pub const MAX_VERTEX_STREAMS: u32 = 0x8E71;
pub const CURRENT_QUERY: u32 = 0x8865;
pub const TIME_ELAPSED: u32 = 0x88BF;
pub const TIMESTAMP: u32 = 0x8E28;
pub const QUERY_BUFFER: u32 = 0x9192;
pub const QUERY_BUFFER_BINDING: u32 = 0x9193;
pub const QUERY_RESULT: u32 = 0x8866;
pub const QUERY_RESULT_AVAILABLE: u32 = 0x8867;
const SAMPLES: u32 = 0x80A9;
const NUM_SAMPLE_COUNTS: u32 = 0x9380;

const VERTEX_SHADER: u32 = 0x8B31;
const FRAGMENT_SHADER: u32 = 0x8B30;

/// A copy of the whole color image, which is the same size on both sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

/// Queries that fail leave `-1`, or `false`, so that no check passes by accident.
pub trait Gl {
    fn version_text(&self) -> String;
    fn has_extension(&self, name: &str) -> bool;
    fn int(&self, name: u32) -> i32;
    fn int_pair(&self, name: u32) -> [i32; 2];
    fn int_at(&self, name: u32, index: u32) -> i32;

    fn is_enabled(&self, capability: u32) -> bool;
    fn is_enabled_at(&self, capability: u32, index: u32) -> bool;
    fn set_enabled(&self, capability: u32, on: bool);
    fn set_enabled_at(&self, capability: u32, index: u32, on: bool);

    fn viewport0(&self) -> [f32; 4];
    /// The `GL_NV_clip_space_w_scaling` coefficients of viewport 0. Only with
    /// that extension.
    fn w_scale0(&self) -> [f32; 2];
    fn set_viewport0(&self, viewport: [f32; 4]);
    fn color_mask0(&self) -> [bool; 4];
    fn set_color_mask0(&self, mask: [bool; 4]);
    fn set_polygon_mode(&self, face: u32, mode: i32);
    fn set_clip_control(&self, origin: i32, depth_mode: i32);
    fn set_clamp_fragment_color(&self, clamp: i32);

    fn bind_framebuffer(&self, target: u32, framebuffer: u32);
    fn use_program(&self, program: u32);
    fn bind_vertex_array(&self, vertex_array: u32);
    /// `GL_TEXTURE0` plus the unit.
    fn set_active_texture(&self, texture: u32);
    fn bind_texture(&self, target: u32, texture: u32);
    fn bind_sampler(&self, unit: u32, sampler: u32);

    /// The name of the query open on `target`, or 0.
    fn current_query(&self, target: u32, stream: u32) -> i32;
    fn program_int(&self, program: u32, name: u32) -> i32;
    /// How many active resources `program` has in this interface.
    fn program_resources(&self, program: u32, interface: u32) -> i32;
    /// With a shader stage as `name`: the program of that stage, or 0.
    fn pipeline_int(&self, pipeline: u32, name: u32) -> i32;
    fn draw_framebuffer_status(&self) -> u32;
    fn attachment_int(&self, attachment: u32, name: u32) -> i32;
    fn is_texture(&self, texture: u32) -> bool;
    fn is_renderbuffer(&self, renderbuffer: u32) -> bool;
    fn is_buffer(&self, buffer: u32) -> bool;
    fn texture_level_int(&self, texture: u32, name: u32) -> i32;
    fn renderbuffer_int(&self, renderbuffer: u32, name: u32) -> i32;
    /// Whether a multisampled texture of this format can have exactly `samples`.
    fn supports_samples(&self, format: u32, samples: i32) -> bool;
}

macro_rules! driver_functions {
    ($($field:ident = $name:literal fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        /// Entry points of one context.
        struct Functions {
            $($field: unsafe extern "system" fn($($arg),*) $(-> $ret)?,)*
        }

        impl Functions {
            /// Gives the name of the first missing entry point as an error.
            ///
            /// # Safety
            /// `resolve` returns 0 or the address of the named OpenGL function.
            unsafe fn load(resolve: impl Fn(&CStr) -> usize) -> Result<Self, &'static CStr> {
                Ok(Self {
                    $($field: {
                        let address = resolve($name);
                        if crate::gl_dispatch::is_wgl_sentinel(address) {
                            return Err($name);
                        }
                        core::mem::transmute::<
                            usize,
                            unsafe extern "system" fn($($arg),*) $(-> $ret)?,
                        >(address)
                    },)*
                })
            }
        }
    };
}

driver_functions! {
    get_string = c"glGetString" fn(u32) -> *const u8;
    get_string_at = c"glGetStringi" fn(u32, u32) -> *const u8;
    get_integer = c"glGetIntegerv" fn(u32, *mut i32);
    get_integer_at = c"glGetIntegeri_v" fn(u32, u32, *mut i32);
    get_float_at = c"glGetFloati_v" fn(u32, u32, *mut f32);
    get_boolean_at = c"glGetBooleani_v" fn(u32, u32, *mut u8);
    is_enabled = c"glIsEnabled" fn(u32) -> u8;
    is_enabled_at = c"glIsEnabledi" fn(u32, u32) -> u8;
    enable = c"glEnable" fn(u32);
    disable = c"glDisable" fn(u32);
    enable_at = c"glEnablei" fn(u32, u32);
    disable_at = c"glDisablei" fn(u32, u32);
    viewport_at = c"glViewportIndexedf" fn(u32, f32, f32, f32, f32);
    color_mask_at = c"glColorMaski" fn(u32, u8, u8, u8, u8);
    polygon_mode = c"glPolygonMode" fn(u32, u32);
    clip_control = c"glClipControl" fn(u32, u32);
    clamp_color = c"glClampColor" fn(u32, u32);

    bind_framebuffer = c"glBindFramebuffer" fn(u32, u32);
    use_program = c"glUseProgram" fn(u32);
    bind_vertex_array = c"glBindVertexArray" fn(u32);
    active_texture = c"glActiveTexture" fn(u32);
    bind_texture = c"glBindTexture" fn(u32, u32);
    bind_sampler = c"glBindSampler" fn(u32, u32);
    bind_buffer = c"glBindBuffer" fn(u32, u32);

    get_query = c"glGetQueryIndexediv" fn(u32, u32, u32, *mut i32);
    get_program = c"glGetProgramiv" fn(u32, u32, *mut i32);
    get_program_interface = c"glGetProgramInterfaceiv" fn(u32, u32, u32, *mut i32);
    get_pipeline = c"glGetProgramPipelineiv" fn(u32, u32, *mut i32);
    check_framebuffer = c"glCheckFramebufferStatus" fn(u32) -> u32;
    check_named_framebuffer = c"glCheckNamedFramebufferStatus" fn(u32, u32) -> u32;
    get_attachment = c"glGetFramebufferAttachmentParameteriv" fn(u32, u32, u32, *mut i32);
    get_named_attachment = c"glGetNamedFramebufferAttachmentParameteriv"
        fn(u32, u32, u32, *mut i32);
    is_texture = c"glIsTexture" fn(u32) -> u8;
    is_renderbuffer = c"glIsRenderbuffer" fn(u32) -> u8;
    is_buffer = c"glIsBuffer" fn(u32) -> u8;
    get_texture_level = c"glGetTextureLevelParameteriv" fn(u32, i32, u32, *mut i32);
    get_renderbuffer = c"glGetNamedRenderbufferParameteriv" fn(u32, u32, *mut i32);
    get_internal_format = c"glGetInternalformativ" fn(u32, u32, u32, i32, *mut i32);

    create_shader = c"glCreateShader" fn(u32) -> u32;
    shader_source = c"glShaderSource" fn(u32, i32, *const *const u8, *const i32);
    compile_shader = c"glCompileShader" fn(u32);
    delete_shader = c"glDeleteShader" fn(u32);
    create_program = c"glCreateProgram" fn() -> u32;
    attach_shader = c"glAttachShader" fn(u32, u32);
    link_program = c"glLinkProgram" fn(u32);
    delete_program = c"glDeleteProgram" fn(u32);
    program_info_log = c"glGetProgramInfoLog" fn(u32, i32, *mut i32, *mut u8);
    shader_info_log = c"glGetShaderInfoLog" fn(u32, i32, *mut i32, *mut u8);
    get_shader = c"glGetShaderiv" fn(u32, u32, *mut i32);
    program_uniform = c"glProgramUniform1i" fn(u32, i32, i32);

    create_vertex_arrays = c"glCreateVertexArrays" fn(i32, *mut u32);
    delete_vertex_arrays = c"glDeleteVertexArrays" fn(i32, *const u32);
    create_framebuffers = c"glCreateFramebuffers" fn(i32, *mut u32);
    delete_framebuffers = c"glDeleteFramebuffers" fn(i32, *const u32);
    create_textures = c"glCreateTextures" fn(u32, i32, *mut u32);
    delete_textures = c"glDeleteTextures" fn(i32, *const u32);
    create_queries = c"glCreateQueries" fn(u32, i32, *mut u32);
    delete_queries = c"glDeleteQueries" fn(i32, *const u32);
    texture_storage = c"glTextureStorage2D" fn(u32, i32, u32, i32, i32);
    texture_storage_multisample =
        c"glTextureStorage2DMultisample" fn(u32, i32, u32, i32, i32, u8);
    texture_parameter = c"glTextureParameteri" fn(u32, u32, i32);
    attach_texture = c"glNamedFramebufferTexture" fn(u32, u32, u32, i32);
    attach_renderbuffer = c"glNamedFramebufferRenderbuffer" fn(u32, u32, u32, u32);

    blit_framebuffer = c"glBlitFramebuffer"
        fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32);
    copy_image = c"glCopyImageSubData" fn(
        u32, u32, i32, i32, i32, i32,
        u32, u32, i32, i32, i32, i32,
        i32, i32, i32
    );
    draw_arrays = c"glDrawArrays" fn(u32, i32, i32);
    query_counter = c"glQueryCounter" fn(u32, u32);
    query_result = c"glGetQueryObjectui64v" fn(u32, u32, *mut u64);
}

/// The driver of one context. Every method must run while it is current.
pub struct RealGl {
    f: Functions,
}

/// Longest text of a driver message that is kept.
const MAX_INFO_LOG: usize = 400;

impl RealGl {
    /// # Safety
    /// The context whose functions `resolve` returns is current, and stays
    /// current during every later call on this value.
    pub unsafe fn load(resolve: impl Fn(&CStr) -> usize) -> Result<Self, &'static CStr> {
        Functions::load(resolve).map(|f| Self { f })
    }

    fn text(&self, pointer: *const u8) -> String {
        if pointer.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(pointer.cast()) }
            .to_string_lossy()
            .into_owned()
    }

    /// Returns a linked program, or what the driver says is wrong.
    pub fn build_program(&self, vertex: &str, fragment: &str) -> Result<u32, String> {
        let f = &self.f;
        unsafe {
            let program = (f.create_program)();
            let mut problem = String::new();
            for (kind, source) in [(VERTEX_SHADER, vertex), (FRAGMENT_SHADER, fragment)] {
                let shader = (f.create_shader)(kind);
                let (text, length) = (source.as_ptr(), source.len() as i32);
                (f.shader_source)(shader, 1, &text, &length);
                (f.compile_shader)(shader);
                let mut compiled = 0;
                // GL_COMPILE_STATUS
                (f.get_shader)(shader, 0x8B81, &mut compiled);
                if compiled == 0 {
                    problem = Self::info_log(|size, length, text| {
                        (f.shader_info_log)(shader, size, length, text);
                    });
                }
                (f.attach_shader)(program, shader);
                // The program keeps it until it is deleted itself.
                (f.delete_shader)(shader);
            }
            (f.link_program)(program);
            if self.program_int(program, LINK_STATUS) == 1 {
                return Ok(program);
            }
            if problem.is_empty() {
                problem = Self::info_log(|size, length, text| {
                    (f.program_info_log)(program, size, length, text);
                });
            }
            (f.delete_program)(program);
            Err(problem)
        }
    }

    fn info_log(read: impl FnOnce(i32, *mut i32, *mut u8)) -> String {
        let mut text = [0u8; MAX_INFO_LOG];
        let mut length = 0;
        read(MAX_INFO_LOG as i32, &mut length, text.as_mut_ptr());
        let length = usize::try_from(length).unwrap_or(0).min(MAX_INFO_LOG);
        String::from_utf8_lossy(&text[..length]).replace(char::is_control, " ")
    }

    pub fn delete_program(&self, program: u32) {
        unsafe { (self.f.delete_program)(program) }
    }

    pub fn set_program_int(&self, program: u32, location: i32, value: i32) {
        unsafe { (self.f.program_uniform)(program, location, value) }
    }

    fn create(&self, create: unsafe extern "system" fn(i32, *mut u32)) -> u32 {
        let mut name = 0;
        unsafe { create(1, &mut name) };
        name
    }

    pub fn create_vertex_array(&self) -> u32 {
        self.create(self.f.create_vertex_arrays)
    }

    pub fn delete_vertex_array(&self, vertex_array: u32) {
        unsafe { (self.f.delete_vertex_arrays)(1, &vertex_array) }
    }

    pub fn create_framebuffer(&self) -> u32 {
        self.create(self.f.create_framebuffers)
    }

    pub fn delete_framebuffer(&self, framebuffer: u32) {
        unsafe { (self.f.delete_framebuffers)(1, &framebuffer) }
    }

    /// An immutable texture with one level. `samples` is 0 for a plain one.
    pub fn create_texture(&self, format: u32, size: Size, samples: i32) -> u32 {
        let f = &self.f;
        let mut name = 0;
        unsafe {
            if samples > 0 {
                (f.create_textures)(TEXTURE_2D_MULTISAMPLE, 1, &mut name);
                (f.texture_storage_multisample)(name, samples, format, size.width, size.height, 1);
            } else {
                (f.create_textures)(TEXTURE_2D, 1, &mut name);
                (f.texture_storage)(name, 1, format, size.width, size.height);
                (f.texture_parameter)(name, TEXTURE_MIN_FILTER, NEAREST as i32);
                (f.texture_parameter)(name, TEXTURE_MAG_FILTER, NEAREST as i32);
            }
        }
        name
    }

    pub fn delete_texture(&self, texture: u32) {
        unsafe { (self.f.delete_textures)(1, &texture) }
    }

    /// `texture` 0 detaches whatever was there.
    pub fn attach_texture(&self, framebuffer: u32, texture: u32) {
        unsafe { (self.f.attach_texture)(framebuffer, COLOR_ATTACHMENT0, texture, 0) }
    }

    pub fn attach_renderbuffer(&self, framebuffer: u32, renderbuffer: u32) {
        unsafe {
            (self.f.attach_renderbuffer)(framebuffer, COLOR_ATTACHMENT0, RENDERBUFFER, renderbuffer)
        }
    }

    pub fn is_complete(&self, framebuffer: u32) -> bool {
        let status = unsafe { (self.f.check_named_framebuffer)(framebuffer, DRAW_FRAMEBUFFER) };
        status == FRAMEBUFFER_COMPLETE
    }

    /// Whether the attached texture has layers: an array, a cube map or a 3D
    /// texture. `GL_TEXTURE_TARGET` would say more, but Mesa refuses that query
    /// in a Compatibility context.
    pub fn is_layered(&self, framebuffer: u32) -> bool {
        0 != self.read(|out| unsafe {
            (self.f.get_named_attachment)(framebuffer, COLOR_ATTACHMENT0, ATTACHMENT_LAYERED, out);
        })
    }

    /// From the bound read framebuffer to the bound draw framebuffer.
    pub fn blit_color(&self, size: Size) {
        let (w, h) = (size.width, size.height);
        unsafe { (self.f.blit_framebuffer)(0, 0, w, h, 0, 0, w, h, COLOR_BUFFER_BIT, NEAREST) }
    }

    /// Copies raw samples. `source_target` is a texture target or
    /// `GL_RENDERBUFFER`.
    pub fn copy_samples(&self, source: u32, source_target: u32, texture: u32, size: Size) {
        let target = TEXTURE_2D_MULTISAMPLE;
        unsafe {
            (self.f.copy_image)(
                source,
                source_target,
                0,
                0,
                0,
                0,
                texture,
                target,
                0,
                0,
                0,
                0,
                size.width,
                size.height,
                1,
            )
        }
    }

    pub fn draw_triangle(&self) {
        unsafe { (self.f.draw_arrays)(TRIANGLES, 0, 3) }
    }

    pub fn create_timestamps<const N: usize>(&self) -> [u32; N] {
        let mut names = [0; N];
        unsafe { (self.f.create_queries)(TIMESTAMP, N as i32, names.as_mut_ptr()) };
        names
    }

    pub fn delete_queries(&self, names: &[u32]) {
        unsafe { (self.f.delete_queries)(names.len() as i32, names.as_ptr()) }
    }

    pub fn record_timestamp(&self, query: u32) {
        unsafe { (self.f.query_counter)(query, TIMESTAMP) }
    }

    /// `GL_QUERY_BUFFER` must have no buffer bound.
    pub fn query_result(&self, query: u32, name: u32) -> u64 {
        let mut value = 0;
        unsafe { (self.f.query_result)(query, name, &mut value) };
        value
    }

    pub fn bind_query_buffer(&self, buffer: u32) {
        unsafe { (self.f.bind_buffer)(QUERY_BUFFER, buffer) }
    }

    /// One value written by a `glGet*iv` function.
    fn read(&self, query: impl FnOnce(*mut i32)) -> i32 {
        // Some names return more values than the one wanted.
        let mut values = [-1; 16];
        query(values.as_mut_ptr());
        values[0]
    }
}

impl Gl for RealGl {
    fn version_text(&self) -> String {
        self.text(unsafe { (self.f.get_string)(VERSION) })
    }

    fn has_extension(&self, name: &str) -> bool {
        let count = u32::try_from(self.int(NUM_EXTENSIONS)).unwrap_or(0);
        (0..count).any(|i| {
            let text = unsafe { (self.f.get_string_at)(EXTENSIONS, i) };
            !text.is_null() && unsafe { CStr::from_ptr(text.cast()) }.to_bytes() == name.as_bytes()
        })
    }

    fn int(&self, name: u32) -> i32 {
        self.read(|out| unsafe { (self.f.get_integer)(name, out) })
    }

    fn int_pair(&self, name: u32) -> [i32; 2] {
        let mut values = [-1; 2];
        unsafe { (self.f.get_integer)(name, values.as_mut_ptr()) };
        values
    }

    fn int_at(&self, name: u32, index: u32) -> i32 {
        self.read(|out| unsafe { (self.f.get_integer_at)(name, index, out) })
    }

    fn is_enabled(&self, capability: u32) -> bool {
        unsafe { (self.f.is_enabled)(capability) != 0 }
    }

    fn is_enabled_at(&self, capability: u32, index: u32) -> bool {
        unsafe { (self.f.is_enabled_at)(capability, index) != 0 }
    }

    fn set_enabled(&self, capability: u32, on: bool) {
        let set = if on { self.f.enable } else { self.f.disable };
        unsafe { set(capability) }
    }

    fn set_enabled_at(&self, capability: u32, index: u32, on: bool) {
        let set = if on {
            self.f.enable_at
        } else {
            self.f.disable_at
        };
        unsafe { set(capability, index) }
    }

    fn viewport0(&self) -> [f32; 4] {
        let mut viewport = [0.0; 4];
        unsafe { (self.f.get_float_at)(VIEWPORT, 0, viewport.as_mut_ptr()) };
        viewport
    }

    fn w_scale0(&self) -> [f32; 2] {
        // GL_VIEWPORT_POSITION_W_SCALE_X_COEFF_NV, then _Y_COEFF_NV. NaN stays
        // if the driver refuses, and is not 0.
        [0x937D, 0x937E].map(|name| {
            let mut value = f32::NAN;
            unsafe { (self.f.get_float_at)(name, 0, &mut value) };
            value
        })
    }

    fn set_viewport0(&self, [x, y, width, height]: [f32; 4]) {
        unsafe { (self.f.viewport_at)(0, x, y, width, height) }
    }

    fn color_mask0(&self) -> [bool; 4] {
        let mut mask = [0; 4];
        unsafe { (self.f.get_boolean_at)(COLOR_WRITEMASK, 0, mask.as_mut_ptr()) };
        mask.map(|on| on != 0)
    }

    fn set_color_mask0(&self, mask: [bool; 4]) {
        let [r, g, b, a] = mask.map(u8::from);
        unsafe { (self.f.color_mask_at)(0, r, g, b, a) }
    }

    fn set_polygon_mode(&self, face: u32, mode: i32) {
        unsafe { (self.f.polygon_mode)(face, mode as u32) }
    }

    fn set_clip_control(&self, origin: i32, depth_mode: i32) {
        unsafe { (self.f.clip_control)(origin as u32, depth_mode as u32) }
    }

    fn set_clamp_fragment_color(&self, clamp: i32) {
        unsafe { (self.f.clamp_color)(CLAMP_FRAGMENT_COLOR, clamp as u32) }
    }

    fn bind_framebuffer(&self, target: u32, framebuffer: u32) {
        unsafe { (self.f.bind_framebuffer)(target, framebuffer) }
    }

    fn use_program(&self, program: u32) {
        unsafe { (self.f.use_program)(program) }
    }

    fn bind_vertex_array(&self, vertex_array: u32) {
        unsafe { (self.f.bind_vertex_array)(vertex_array) }
    }

    fn set_active_texture(&self, texture: u32) {
        unsafe { (self.f.active_texture)(texture) }
    }

    fn bind_texture(&self, target: u32, texture: u32) {
        unsafe { (self.f.bind_texture)(target, texture) }
    }

    fn bind_sampler(&self, unit: u32, sampler: u32) {
        unsafe { (self.f.bind_sampler)(unit, sampler) }
    }

    fn current_query(&self, target: u32, stream: u32) -> i32 {
        self.read(|out| unsafe { (self.f.get_query)(target, stream, CURRENT_QUERY, out) })
    }

    fn program_resources(&self, program: u32, interface: u32) -> i32 {
        self.read(|out| unsafe {
            (self.f.get_program_interface)(program, interface, ACTIVE_RESOURCES, out);
        })
    }

    fn pipeline_int(&self, pipeline: u32, name: u32) -> i32 {
        self.read(|out| unsafe { (self.f.get_pipeline)(pipeline, name, out) })
    }

    fn program_int(&self, program: u32, name: u32) -> i32 {
        self.read(|out| unsafe { (self.f.get_program)(program, name, out) })
    }

    fn draw_framebuffer_status(&self) -> u32 {
        unsafe { (self.f.check_framebuffer)(DRAW_FRAMEBUFFER) }
    }

    fn attachment_int(&self, attachment: u32, name: u32) -> i32 {
        self.read(|out| unsafe {
            (self.f.get_attachment)(DRAW_FRAMEBUFFER, attachment, name, out);
        })
    }

    fn is_texture(&self, texture: u32) -> bool {
        unsafe { (self.f.is_texture)(texture) != 0 }
    }

    fn is_renderbuffer(&self, renderbuffer: u32) -> bool {
        unsafe { (self.f.is_renderbuffer)(renderbuffer) != 0 }
    }

    fn is_buffer(&self, buffer: u32) -> bool {
        unsafe { (self.f.is_buffer)(buffer) != 0 }
    }

    fn texture_level_int(&self, texture: u32, name: u32) -> i32 {
        self.read(|out| unsafe { (self.f.get_texture_level)(texture, 0, name, out) })
    }

    fn renderbuffer_int(&self, renderbuffer: u32, name: u32) -> i32 {
        self.read(|out| unsafe { (self.f.get_renderbuffer)(renderbuffer, name, out) })
    }

    fn supports_samples(&self, format: u32, samples: i32) -> bool {
        let target = TEXTURE_2D_MULTISAMPLE;
        let get = self.f.get_internal_format;
        let count = self.read(|out| unsafe { get(target, format, NUM_SAMPLE_COUNTS, 1, out) });
        let mut counts = [0; 16];
        let count = usize::try_from(count).unwrap_or(0).min(counts.len());
        unsafe { get(target, format, SAMPLES, count as i32, counts.as_mut_ptr()) };
        counts[..count].contains(&samples)
    }
}

/// Offscreen targets never describe the window.
pub const fn is_color_attachment(buffer: u32) -> bool {
    matches!(buffer, COLOR_ATTACHMENT0..=COLOR_ATTACHMENT31)
}
