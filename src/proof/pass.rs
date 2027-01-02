//! The `identity` and `tint` passes (ADR 0003 §4): copy the scene, then draw the
//! copy back over it.

use core::ffi::CStr;
use std::time::{Duration, Instant};

use super::boundary::Target;
use super::checks::{check, check_version, Cleared, ConditionalRender, Context};
use super::checks::{Reason, Scene, SceneImage, Skip};
use super::faults;
use super::gl::*;
use super::guard::{GlStateGuard, PassSetup};
use crate::config::ProofPass;

const VERTEX: &str = include_str!("shaders/fullscreen.vert");
const FRAGMENT: &str = include_str!("shaders/proof.frag");
const SCENE_LOCATION: i32 = 0;

fn fragment_source(pass: ProofPass, multisampled: bool) -> String {
    let mut source = String::from("#version 450 core\n");
    if multisampled {
        source += "#define MULTISAMPLED\n";
    }
    if pass == ProofPass::Tint {
        source += "#define TINT\n";
    }
    source + FRAGMENT
}

/// Count, total and largest of a duration.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Durations {
    pub count: u32,
    pub total: Duration,
    pub max: Duration,
}

impl Durations {
    fn add(&mut self, value: Duration) {
        self.count += 1;
        self.total += value;
        self.max = self.max.max(value);
    }
}

/// What the passes cost. Times of the CPU and of the GPU are never mixed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Costs {
    /// CPU: looking for reasons not to draw, and preparing the copy.
    pub checks: Durations,
    /// CPU: saving, setting and restoring the host's state.
    pub guard: Durations,
    /// GPU: the copy and the draw.
    pub gpu: Durations,
    /// Passes without a GPU time, because earlier results were not ready.
    pub gpu_missed: u32,
    /// Passes drawn inside a `GL_TIME_ELAPSED` query of the host, whose result
    /// includes them.
    pub inside_host_timer: u32,
}

/// Pairs of timestamp queries, read later so that nothing waits for the GPU.
struct Timestamps<const PAIRS: usize> {
    queries: [[u32; 2]; PAIRS],
    pending: [bool; PAIRS],
    next: usize,
}

const TIMESTAMP_PAIRS: usize = 4;

impl Timestamps<TIMESTAMP_PAIRS> {
    fn new(gl: &RealGl) -> Self {
        let names = gl.create_timestamps::<{ TIMESTAMP_PAIRS * 2 }>();
        Self {
            queries: core::array::from_fn(|i| [names[2 * i], names[2 * i + 1]]),
            pending: [false; TIMESTAMP_PAIRS],
            next: 0,
        }
    }

    /// Reads the results that are ready. With a query buffer bound, a result
    /// would be written into the host's buffer.
    fn collect(&mut self, gl: &RealGl, costs: &mut Costs) {
        if !self.pending.contains(&true) {
            return;
        }
        let bound = gl.int(QUERY_BUFFER_BINDING) as u32;
        // A deleted name could not be bound again.
        if bound != 0 && !gl.is_buffer(bound) {
            return;
        }
        let _restore = (bound != 0 && faults::sets("query_buffer"))
            .then(|| QueryBufferGuard::unbind(gl, bound));
        for (pending, [begin, end]) in self.pending.iter_mut().zip(self.queries) {
            if *pending && gl.query_result(end, QUERY_RESULT_AVAILABLE) != 0 {
                let [begin, end] = [begin, end].map(|query| gl.query_result(query, QUERY_RESULT));
                costs
                    .gpu
                    .add(Duration::from_nanos(end.saturating_sub(begin)));
                *pending = false;
            }
        }
    }

    /// The pair to use for this pass, if it is free.
    fn take(&mut self, costs: &mut Costs) -> Option<[u32; 2]> {
        if self.pending[self.next] {
            costs.gpu_missed += 1;
            return None;
        }
        let pair = self.queries[self.next];
        self.pending[self.next] = true;
        self.next = (self.next + 1) % TIMESTAMP_PAIRS;
        Some(pair)
    }
}

struct QueryBufferGuard<'a> {
    gl: &'a RealGl,
    buffer: u32,
}

impl<'a> QueryBufferGuard<'a> {
    fn unbind(gl: &'a RealGl, buffer: u32) -> Self {
        let guard = Self { gl, buffer };
        gl.bind_query_buffer(0);
        guard
    }
}

impl Drop for QueryBufferGuard<'_> {
    fn drop(&mut self) {
        if faults::restores("query_buffer") {
            self.gl.bind_query_buffer(self.buffer);
        }
    }
}

/// The texture that holds the copy of the scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CopyShape {
    format: u32,
    size: Size,
    samples: i32,
}

/// Everything that the proxy owns in one context. It never keeps an object of
/// the host: names are looked up again for every pass.
struct Objects {
    single_sampled: u32,
    multisampled: u32,
    vertex_array: u32,
    /// Holds the scene during a pass only.
    scene_framebuffer: u32,
    copy_framebuffer: u32,
    /// The texture is 0 if the driver refused this shape.
    copy: Option<(CopyShape, u32)>,
    timestamps: Timestamps<TIMESTAMP_PAIRS>,
}

impl Objects {
    fn new(gl: &RealGl, pass: ProofPass) -> Result<Self, String> {
        let build = |multisampled| gl.build_program(VERTEX, &fragment_source(pass, multisampled));
        let single_sampled = build(false)?;
        let multisampled = build(true).inspect_err(|_| gl.delete_program(single_sampled))?;
        Ok(Self {
            single_sampled,
            multisampled,
            vertex_array: gl.create_vertex_array(),
            scene_framebuffer: gl.create_framebuffer(),
            copy_framebuffer: gl.create_framebuffer(),
            copy: None,
            timestamps: Timestamps::new(gl),
        })
    }

    fn delete(&self, gl: &RealGl) {
        gl.delete_program(self.single_sampled);
        gl.delete_program(self.multisampled);
        gl.delete_vertex_array(self.vertex_array);
        gl.delete_framebuffer(self.scene_framebuffer);
        gl.delete_framebuffer(self.copy_framebuffer);
        if let Some((_, texture)) = self.copy {
            gl.delete_texture(texture);
        }
        gl.delete_queries(self.timestamps.queries.as_flattened());
    }

    /// A texture for the copy, made again only when the scene changes shape.
    fn copy_for(&mut self, gl: &RealGl, scene: &Scene) -> Result<u32, Skip> {
        let shape = CopyShape {
            format: scene.copy_format,
            size: scene.size,
            samples: scene.samples,
        };
        let known = self.copy.filter(|(known, _)| *known == shape);
        let texture = match known {
            Some((_, texture)) => texture,
            None => {
                if let Some((_, old)) = self.copy.take() {
                    gl.delete_texture(old);
                }
                let texture = self.create_copy(gl, shape);
                self.copy = Some((shape, texture));
                texture
            }
        };
        if texture == 0 {
            return Err(Skip {
                reason: Reason::NoScratchTexture,
                detail: shape.format,
            });
        }
        Ok(texture)
    }

    fn create_copy(&self, gl: &RealGl, shape: CopyShape) -> u32 {
        let texture = gl.create_texture(shape.format, shape.size, shape.samples);
        let actual = CopyShape {
            format: gl.texture_level_int(texture, TEXTURE_INTERNAL_FORMAT) as u32,
            size: Size {
                width: gl.texture_level_int(texture, TEXTURE_WIDTH),
                height: gl.texture_level_int(texture, TEXTURE_HEIGHT),
            },
            samples: gl.texture_level_int(texture, TEXTURE_SAMPLES),
        };
        gl.attach_texture(self.copy_framebuffer, texture);
        if actual == shape && gl.is_complete(self.copy_framebuffer) {
            return texture;
        }
        gl.delete_texture(texture);
        0
    }
}

/// Attaches the scene to the proxy's framebuffer, and detaches it afterwards, so
/// that the proxy never keeps the host's image alive.
struct AttachedScene<'a> {
    gl: &'a RealGl,
    framebuffer: u32,
}

impl<'a> AttachedScene<'a> {
    fn new(gl: &'a RealGl, framebuffer: u32, image: SceneImage) -> Self {
        let attached = Self { gl, framebuffer };
        match image {
            SceneImage::Texture(name) => gl.attach_texture(framebuffer, name),
            SceneImage::Renderbuffer(name) => gl.attach_renderbuffer(framebuffer, name),
        }
        attached
    }
}

impl Drop for AttachedScene<'_> {
    fn drop(&mut self) {
        self.gl.attach_texture(self.framebuffer, 0);
    }
}

struct Driver {
    gl: RealGl,
    context: Context,
    /// Made once the checks pass: a host that is compiling a display list, for
    /// example, must not see any of these calls.
    objects: Option<Result<Objects, Skip>>,
}

/// The pass in one context. Empty until its first candidate.
#[derive(Default)]
pub struct PassContext {
    /// An error stays for the lifetime of the context.
    driver: Option<Result<Driver, Skip>>,
    /// One bit per [`Reason`] that the log already has for this context.
    logged: u32,
}

/// One call of [`PassContext::run`].
pub struct Request<'a> {
    pub pass: ProofPass,
    /// Otherwise only check and prepare.
    pub draw: bool,
    pub target: Target,
    pub conditional: ConditionalRender,
    /// The driver's own address of an OpenGL function, or 0.
    pub resolve: &'a dyn Fn(&CStr) -> usize,
    /// `GL_VERSION`, from OpenGL 1.1.
    pub version_text: &'a dyn Fn() -> String,
    pub log_problem: &'a dyn Fn(&str),
}

impl PassContext {
    /// Returns the scene, or why nothing was drawn.
    ///
    /// # Safety
    /// The context that owns `self` is current.
    pub unsafe fn run(&mut self, request: &Request, costs: &mut Costs) -> Result<Scene, Skip> {
        let driver = match self.driver.get_or_insert_with(|| Driver::load(request)) {
            Ok(driver) => driver,
            Err(skip) => return Err(*skip),
        };
        driver.run(request, costs)
    }

    /// Whether this is the first time that the context has this reason.
    pub fn is_first(&mut self, reason: Reason) -> bool {
        let bit = 1 << reason as u32;
        let first = self.logged & bit == 0;
        self.logged |= bit;
        first
    }

    /// # Safety
    /// The context that owns `self` is current.
    pub unsafe fn delete_objects(&mut self) {
        if let Some(Ok(driver)) = self.driver.take() {
            if let Some(Ok(objects)) = driver.objects {
                objects.delete(&driver.gl);
            }
        }
    }
}

impl Driver {
    unsafe fn load(request: &Request) -> Result<Self, Skip> {
        check_version(&(request.version_text)())?;
        let gl = RealGl::load(request.resolve).map_err(|name| {
            (request.log_problem)(&format!("the driver has no {}", name.to_string_lossy()));
            Skip {
                reason: Reason::MissingFunction,
                detail: 0,
            }
        })?;
        let context = Context::read(&gl)?;
        Ok(Self {
            gl,
            context,
            objects: None,
        })
    }

    fn run(&mut self, request: &Request, costs: &mut Costs) -> Result<Scene, Skip> {
        let Self {
            gl,
            context,
            objects,
        } = self;
        let started = Instant::now();
        let cleared = check(gl, context, request.conditional, request.target)?;
        let scene = cleared.scene;
        let objects = objects
            .get_or_insert_with(|| {
                Objects::new(gl, request.pass).map_err(|problem| {
                    (request.log_problem)(&format!("shader not compiled: {problem}"));
                    Skip {
                        reason: Reason::ShaderFailed,
                        detail: 0,
                    }
                })
            })
            .as_mut()
            .map_err(|skip| *skip)?;
        let copy = objects.copy_for(gl, &scene)?;
        let attached = AttachedScene::new(gl, objects.scene_framebuffer, scene.image);
        // The proxy attaches all layers, where the host may show only one.
        if matches!(scene.image, SceneImage::Texture(_)) && gl.is_layered(attached.framebuffer) {
            return Err(Skip {
                reason: Reason::UnsupportedTexture,
                detail: 0,
            });
        }
        if !gl.is_complete(attached.framebuffer) {
            return Err(Skip {
                reason: Reason::NoScratchTexture,
                detail: 0,
            });
        }
        if request.draw {
            costs.checks.add(started.elapsed());
            objects.timestamps.collect(gl, costs);
            let timestamps = objects.timestamps.take(costs);
            costs.inside_host_timer += u32::from(cleared.host_timer_open);
            draw(
                gl,
                context,
                objects,
                &cleared,
                copy,
                timestamps,
                costs,
                request.pass,
            );
        }
        Ok(scene)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    gl: &RealGl,
    context: &Context,
    objects: &Objects,
    cleared: &Cleared,
    copy: u32,
    timestamps: Option<[u32; 2]>,
    costs: &mut Costs,
    pass: ProofPass,
) {
    let scene = &cleared.scene;
    let (program, texture_target) = if scene.samples > 0 {
        (objects.multisampled, TEXTURE_2D_MULTISAMPLE)
    } else {
        (objects.single_sampled, TEXTURE_2D)
    };
    gl.set_program_int(program, SCENE_LOCATION, cleared.texture_unit as i32);

    let entering = Instant::now();
    let guard = GlStateGuard::enter(
        gl,
        context.profile,
        PassSetup {
            draw_framebuffer: objects.copy_framebuffer,
            read_framebuffer: objects.scene_framebuffer,
            program,
            vertex_array: objects.vertex_array,
            texture_unit: cleared.texture_unit,
            size: scene.size,
            color_mask: [true, true, true, pass != ProofPass::Tint],
        },
    );
    let entered = Instant::now();
    if let Some([begin, _]) = timestamps {
        gl.record_timestamp(begin);
    }
    match scene.image {
        // glCopyImageSubData refuses a texture that is not mipmap-complete.
        _ if scene.samples == 0 => gl.blit_color(scene.size),
        // A blit would need the same sample locations, and could resolve.
        SceneImage::Texture(name) => {
            gl.copy_samples(name, TEXTURE_2D_MULTISAMPLE, copy, scene.size);
        }
        SceneImage::Renderbuffer(name) => gl.copy_samples(name, RENDERBUFFER, copy, scene.size),
    }
    guard.bind_texture(texture_target, copy);
    guard.bind_draw_framebuffer(objects.scene_framebuffer);
    gl.draw_triangle();
    if let Some([_, end]) = timestamps {
        gl.record_timestamp(end);
    }
    let drawn = Instant::now();
    drop(guard);
    costs.guard.add(entered - entering + drawn.elapsed());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_pass_has_its_own_fragment_shader() {
        let has = |pass, multisampled, text: &str| {
            fragment_source(pass, multisampled)
                .lines()
                .any(|line| line == text)
        };
        for pass in [ProofPass::Identity, ProofPass::Tint] {
            for multisampled in [false, true] {
                let source = fragment_source(pass, multisampled);
                // Nothing may come before #version.
                assert!(source.starts_with("#version 450 core\n"));
                assert_eq!(
                    has(pass, multisampled, "#define TINT"),
                    pass == ProofPass::Tint
                );
                assert_eq!(
                    has(pass, multisampled, "#define MULTISAMPLED"),
                    multisampled
                );
            }
        }
    }

    #[test]
    fn durations_keep_the_total_and_the_largest() {
        let mut durations = Durations::default();
        for ms in [3, 9, 6] {
            durations.add(Duration::from_millis(ms));
        }
        assert_eq!(durations.count, 3);
        assert_eq!(durations.total, Duration::from_millis(18));
        assert_eq!(durations.max, Duration::from_millis(9));
    }

    #[test]
    fn every_reason_has_a_bit_and_is_first_once() {
        assert!(Reason::ALL.len() <= u32::BITS as usize);
        let mut context = PassContext::default();
        for &reason in Reason::ALL {
            assert!(context.is_first(reason));
            assert!(!context.is_first(reason));
        }
    }
}
