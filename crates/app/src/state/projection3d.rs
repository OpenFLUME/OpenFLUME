//! The orthographic camera behind the canvas 3D view (port of
//! `src/ui/projection3d.ts`).
//!
//! Pure geometry: physical metres in the z-up lab frame go in, screen-basis
//! metres plus a depth scalar come out.  Nothing here knows about pixels, egui
//! or the schema: the caller scales by its own pixels-per-metre (see
//! [`physical_layout`](super::physical_layout)) and decides what depth means
//! visually.
//!
//! Orientation contract (the reason the 2D and 3D views are comparable): at the
//! identity camera (yaw 0, pitch 0) screen x is physical x and screen y is
//! physical −z, because screen y grows downward while elevation grows up.  A
//! model whose physical coordinates were inferred from the schematic therefore
//! projects back to exactly its schematic layout at the Front preset.

use openflume_core::js_compat::{js_max, js_min};

/// Camera orientation in degrees.  Yaw spins about the up axis (z), pitch lifts
/// the camera above the horizon (+90 looks straight down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera3D {
    pub yaw: f64,
    pub pitch: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectedPoint {
    /// Screen right, in the same length unit as the input.
    pub x: f64,
    /// Screen down, in the same length unit as the input.
    pub y: f64,
    /// Distance along the view direction; larger is farther from the camera.
    pub depth: f64,
}

/// The camera presets: the six axis views in opposite pairs, named by the
/// side of the model they look at (Front is the −Y side, Right the +X side,
/// Bottom the −Z side, looking up), plus the default three-quarter view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewPreset {
    Front,
    Back,
    Top,
    Bottom,
    Right,
    Left,
    Iso,
}

impl ViewPreset {
    pub fn camera(self) -> Camera3D {
        let at = |yaw, pitch| Camera3D { yaw, pitch };
        match self {
            ViewPreset::Front => at(0.0, 0.0),
            ViewPreset::Back => at(180.0, 0.0),
            ViewPreset::Top => at(0.0, 90.0),
            ViewPreset::Bottom => at(0.0, -90.0),
            ViewPreset::Right => at(90.0, 0.0),
            ViewPreset::Left => at(-90.0, 0.0),
            // A three-quarter axonometric (not the strict 35.264° isometric)
            // chosen so a mostly-planar network still reads clearly while
            // genuine depth separates.
            ViewPreset::Iso => at(35.0, 25.0),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ViewPreset::Front => "Front",
            ViewPreset::Back => "Back",
            ViewPreset::Top => "Top",
            ViewPreset::Bottom => "Bottom",
            ViewPreset::Right => "Right",
            ViewPreset::Left => "Left",
            ViewPreset::Iso => "Iso",
        }
    }

    /// The tooltip: which side of the model the preset shows.
    pub fn description(self) -> &'static str {
        match self {
            ViewPreset::Front => "Front: the −Y side, matches the 2D schematic layout",
            ViewPreset::Back => "Back: the +Y side",
            ViewPreset::Top => "Top: the +Z side, looking down",
            ViewPreset::Bottom => "Bottom: the −Z side, looking up",
            ViewPreset::Right => "Right: the +X side",
            ViewPreset::Left => "Left: the −X side",
            ViewPreset::Iso => "Iso: the three-quarter view from above",
        }
    }
}

/// Button order of the camera presets.
pub const VIEW_PRESET_ORDER: [ViewPreset; 7] = [
    ViewPreset::Iso,
    ViewPreset::Front,
    ViewPreset::Top,
    ViewPreset::Right,
    ViewPreset::Back,
    ViewPreset::Bottom,
    ViewPreset::Left,
];

/// The axis presets as the controls lay them out: each column an opposite
/// pair (Front / Back, Top / Bottom, Right / Left).
pub const VIEW_PRESET_PAIRS: [(ViewPreset, ViewPreset); 3] = [
    (ViewPreset::Front, ViewPreset::Back),
    (ViewPreset::Top, ViewPreset::Bottom),
    (ViewPreset::Right, ViewPreset::Left),
];

/// Entering the 3D view lands here: a gentle tilt of the familiar schematic.
pub const DEFAULT_CAMERA: Camera3D = Camera3D {
    yaw: 35.0,
    pitch: 25.0,
};

/// Degrees of orbit per dragged pixel.
pub const ORBIT_DEGREES_PER_PIXEL: f64 = 0.4;

const DEG: f64 = std::f64::consts::PI / 180.0;

/// The whole range from straight up (−90, under the model) to straight down
/// (+90).  Beyond them the turntable would turn the model upside down.  The
/// ends themselves are safe: the screen basis is built from yaw and
/// pitch directly, so there is no gimbal singularity at ±90°.
pub fn clamp_pitch(pitch: f64) -> f64 {
    js_min(90.0, js_max(-90.0, pitch))
}

/// Wrap yaw into (−180, 180] so the readout never drifts to 3600°.
pub fn normalize_yaw(yaw: f64) -> f64 {
    let wrapped = (((yaw + 180.0) % 360.0) + 360.0) % 360.0 - 180.0;
    // −180 and 180 are the same orientation; prefer the positive end.
    if wrapped == -180.0 { 180.0 } else { wrapped }
}

pub fn normalize_camera(camera: Camera3D) -> Camera3D {
    Camera3D {
        yaw: normalize_yaw(camera.yaw),
        pitch: clamp_pitch(camera.pitch),
    }
}

/// True iff the camera is the identity, i.e. the projection is a no-op.
pub fn is_front_camera(camera: Camera3D) -> bool {
    normalize_yaw(camera.yaw) == 0.0 && clamp_pitch(camera.pitch) == 0.0
}

/// The preset the camera currently equals (after normalisation), if any.
pub fn matching_preset(camera: Camera3D) -> Option<ViewPreset> {
    let c = normalize_camera(camera);
    VIEW_PRESET_ORDER
        .into_iter()
        .find(|p| normalize_camera(p.camera()) == c)
}

/// Orbit by a pointer drag of `(dx, dy)` pixels: dragging right spins the model
/// right (yaw), dragging down tips the camera over the model (pitch).
pub fn orbit(camera: Camera3D, dx: f64, dy: f64) -> Camera3D {
    normalize_camera(Camera3D {
        yaw: camera.yaw + dx * ORBIT_DEGREES_PER_PIXEL,
        pitch: camera.pitch + dy * ORBIT_DEGREES_PER_PIXEL,
    })
}

struct Basis {
    right: Point3,
    up: Point3,
    forward: Point3,
}

/// Orthonormal screen basis for a camera.  Yaw rotates `right`/`forward` in the
/// horizontal plane about the fixed up axis; pitch then rotates `up`/`forward`
/// about `right`.  Because the basis is built directly rather than composed from
/// Euler angles there is no gimbal degeneracy at ±90°.
fn basis_for(camera: Camera3D) -> Basis {
    let yaw = normalize_yaw(camera.yaw) * DEG;
    let pitch = clamp_pitch(camera.pitch) * DEG;
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    // Horizontal-plane axes after yaw, with the world up axis untouched.
    let right = Point3 {
        x: cy,
        y: sy,
        z: 0.0,
    };
    let flat = Point3 {
        x: -sy,
        y: cy,
        z: 0.0,
    };
    Basis {
        right,
        up: Point3 {
            x: sp * flat.x,
            y: sp * flat.y,
            z: cp,
        },
        forward: Point3 {
            x: cp * flat.x,
            y: cp * flat.y,
            z: -sp,
        },
    }
}

/// The direction the camera looks along, in the z-up world frame: its z is
/// negative above the horizon (looking down), positive below it (looking up
/// at the −Z side).
pub fn view_direction(camera: Camera3D) -> Point3 {
    basis_for(camera).forward
}

fn dot(a: Point3, b: Point3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

/// Project a physical point to screen-basis coordinates.  Screen y is negated
/// against the up axis so that greater elevation renders higher on screen.
pub fn project(point: Point3, camera: Camera3D) -> ProjectedPoint {
    let Basis { right, up, forward } = basis_for(camera);
    ProjectedPoint {
        x: dot(point, right),
        y: -dot(point, up),
        depth: dot(point, forward),
    }
}

/// The projected unit axes, for the orientation triad: `(x, y, z)` → screen
/// direction (right, down) and depth.
pub fn axis_triad(camera: Camera3D) -> [ProjectedPoint; 3] {
    [
        project(
            Point3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            camera,
        ),
        project(
            Point3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            camera,
        ),
        project(
            Point3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            camera,
        ),
    ]
}

/// A world axis for the orientation triad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

/// One end of a triad axis: `positive` is the +X / +Y / +Z end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TriadHandle {
    pub axis: Axis,
    pub positive: bool,
    /// Screen direction (right, down) of the unit axis end, and its depth
    /// (larger is farther from the camera).
    pub at: ProjectedPoint,
}

impl TriadHandle {
    pub fn label(&self) -> &'static str {
        match (self.axis, self.positive) {
            (Axis::X, true) => "X",
            (Axis::Y, true) => "Y",
            (Axis::Z, true) => "Z",
            (Axis::X, false) => "−X",
            (Axis::Y, false) => "−Y",
            (Axis::Z, false) => "−Z",
        }
    }
}

/// Both ends of the three axes, farthest first (the painting order: the end
/// nearest the camera is drawn last, on top).  Seen from below, the −Z end
/// faces the viewer; from above, the +Z end.
pub fn triad_handles(camera: Camera3D) -> [TriadHandle; 6] {
    let [x, y, z] = axis_triad(camera);
    let neg = |p: ProjectedPoint| ProjectedPoint {
        x: -p.x,
        y: -p.y,
        depth: -p.depth,
    };
    let h = |axis, positive, at| TriadHandle { axis, positive, at };
    let mut out = [
        h(Axis::X, true, x),
        h(Axis::Y, true, y),
        h(Axis::Z, true, z),
        h(Axis::X, false, neg(x)),
        h(Axis::Y, false, neg(y)),
        h(Axis::Z, false, neg(z)),
    ];
    out.sort_by(|a, b| b.at.depth.total_cmp(&a.at.depth));
    out
}

/// Depth-to-opacity cue: `t` is the normalised depth (0 nearest, 1 farthest);
/// far elements fade but stay legible and clickable.
pub const NEAR_OPACITY: f64 = 1.0;
pub const FAR_OPACITY: f64 = 0.55;

pub fn depth_opacity(t: f64) -> f64 {
    let clamped = js_min(1.0, js_max(0.0, t));
    NEAR_OPACITY + (FAR_OPACITY - NEAR_OPACITY) * clamped
}

/// Painter's-algorithm stacking order: nearer elements sit above farther ones.
/// Kept strictly positive so projected nodes never fall behind the edge layer.
pub fn depth_z_index(t: f64) -> i32 {
    let clamped = js_min(1.0, js_max(0.0, t));
    1 + openflume_core::js_compat::js_round((1.0 - clamped) * 100.0) as i32
}

/// The camera readout, e.g. `yaw 35° · pitch 25°`.
pub fn camera_readout(camera: Camera3D) -> String {
    let c = normalize_camera(camera);
    format!(
        "yaw {}° · pitch {}°",
        openflume_core::js_compat::js_round(c.yaw) as i64,
        openflume_core::js_compat::js_round(c.pitch) as i64
    )
}
