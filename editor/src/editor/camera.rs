//! The editor's camera: over the ground, panned with the arrows or WASD, a drag of the right or
//! middle button or two fingers on a trackpad, zoomed about the pointer with the wheel or a
//! pinch.

use bevy::input::gestures::PinchGesture;
use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::math::DVec2;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use opensacred_mapedit::coords;

use crate::daynight::Night;
use crate::frame;
use crate::game::AppState;
use crate::hud::Pointer;
use crate::iso;

/// The closest and the widest view: the original's closest, and further out than its widest to
/// see more of a map.
pub const ZOOM: std::ops::RangeInclusive<f32> = 0.5..=3.0;
/// Pixels of the original's screen a second that the keys pan at zoom 1.
const PAN: f64 = 900.0;

/// Where the editor looks: the screen's point under the window's middle, in the original's pixels
/// at zoom 1 (`coords`), and the zoom (2 shows twice the world).
#[derive(Resource, Debug, Clone, Copy)]
pub struct Look {
    pub at: DVec2,
    pub zoom: f32,
}

impl Look {
    /// The middle of sector `at` at zoom 1.
    pub fn sector(at: (u32, u32)) -> Self {
        let middle = coords::GlobalCell::middle_of(at);
        #[expect(clippy::cast_precision_loss, reason = "a cell of the world")]
        let (x, y) = coords::to_screen((middle.x as f64, middle.y as f64));
        Self {
            at: DVec2::new(x, y),
            zoom: 1.0,
        }
    }

    /// Pixels of the original's screen at zoom 1 per logical pixel of a window `height` high.
    pub fn pixels(&self, height: f32) -> f64 {
        f64::from(self.zoom) * f64::from(iso::SCREEN_HEIGHT) / f64::from(height.max(1.0))
    }

    /// The screen's point under the point `pointer` of a window of `window` logical pixels.
    pub fn under(&self, pointer: Vec2, window: Vec2) -> DVec2 {
        self.at + (pointer - window / 2.0).as_dvec2() * self.pixels(window.y)
    }

    /// Half of what a window of `window` logical pixels shows, in the original's pixels.
    pub fn half(&self, window: Vec2) -> DVec2 {
        window.as_dvec2() / 2.0 * self.pixels(window.y)
    }

    /// Zooms by `factor` about the point `pointer` of the window, which stays where it is.
    pub fn zoom_about(&mut self, factor: f32, pointer: Vec2, window: Vec2) {
        let held = self.under(pointer, window);
        self.zoom = (self.zoom * factor).clamp(*ZOOM.start(), *ZOOM.end());
        self.at += held - self.under(pointer, window);
    }

    /// The point of the ground that it looks at.
    pub fn target(&self) -> Vec3 {
        let (x, y) = coords::from_screen((self.at.x, self.at.y));
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a cell of the world, to the precision that the game draws at"
        )]
        iso::ground(x as f32, y as f32)
    }
}

/// Whether Command or Control is held, which turns the keys and the trackpad to other uses.
fn command_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.any_pressed([
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ])
}

/// Pans with the arrows or WASD, whatever the pointer is over.
fn pan_keys(mut look: ResMut<Look>, time: Res<Time<Real>>, keys: Res<ButtonInput<KeyCode>>) {
    let pan = |pressed: [KeyCode; 2]| f64::from(u8::from(keys.any_pressed(pressed)));
    let direction = DVec2::new(
        pan([KeyCode::ArrowRight, KeyCode::KeyD]) - pan([KeyCode::ArrowLeft, KeyCode::KeyA]),
        pan([KeyCode::ArrowDown, KeyCode::KeyS]) - pan([KeyCode::ArrowUp, KeyCode::KeyW]),
    );
    if direction != DVec2::ZERO && !command_held(&keys) {
        let step = PAN * f64::from(look.zoom) * time.delta_secs_f64();
        look.at += direction * step;
    }
}

/// Pans with a drag of the right or middle button or two fingers on a trackpad, and zooms with
/// the wheel, a pinch or Command and two fingers, over the world alone.
fn mouse(
    mut look: ResMut<Look>,
    (keys, buttons): (Res<ButtonInput<KeyCode>>, Res<ButtonInput<MouseButton>>),
    (pointer, scroll, mut pinches): (
        Res<Pointer>,
        Res<AccumulatedMouseScroll>,
        MessageReader<PinchGesture>,
    ),
    window: Single<&Window, With<PrimaryWindow>>,
    mut dragged: Local<Option<Vec2>>,
) {
    let size = Vec2::new(window.width(), window.height());
    // A drag keeps the ground under the pointer.
    let dragging = buttons.any_pressed([MouseButton::Right, MouseButton::Middle]);
    let now = pointer.0.filter(|_| dragging);
    if let (Some(from), Some(to)) = (*dragged, now) {
        let scale = look.pixels(size.y);
        look.at -= (to - from).as_dvec2() * scale;
    }
    *dragged = now;
    let about = pointer.0.unwrap_or(size / 2.0);
    let command = command_held(&keys);
    if scroll.delta != Vec2::ZERO {
        match scroll.unit {
            // Two fingers on a trackpad move the map; with Command they zoom it.
            MouseScrollUnit::Pixel if !command => {
                let scale = look.pixels(size.y);
                look.at -= scroll.delta.as_dvec2() * scale;
            }
            MouseScrollUnit::Pixel => {
                look.zoom_about(1.002_f32.powf(-scroll.delta.y), about, size);
            }
            MouseScrollUnit::Line => {
                look.zoom_about(1.15_f32.powf(-scroll.delta.y.signum()), about, size);
            }
        }
    }
    for PinchGesture(pinch) in pinches.read() {
        look.zoom_about(1.0 / (1.0 + pinch).max(0.1), about, size);
    }
}

/// Shows the world by full daylight, whatever the map's place: the camera's night as it comes,
/// which only a game's clock changes otherwise.
fn daylight(mut nights: Query<&mut Night, Added<Night>>) {
    for mut night in &mut nights {
        *night = Night::day();
    }
}

/// Puts the world's cameras where the editor looks.
fn apply(
    look: Res<Look>,
    mut eyes: Query<&mut Transform, iso::Eye<With<Camera>>>,
    mut projections: Query<&mut Projection, (With<Camera>, Without<iso::Apart>)>,
) {
    let view = iso::view_of(look.target());
    for mut eye in &mut eyes {
        eye.set_if_neq(view);
    }
    for mut projection in &mut projections {
        if let Projection::Orthographic(ortho) = &*projection
            && ortho.scale != look.zoom
            && let Projection::Orthographic(ortho) = &mut *projection
        {
            ortho.scale = look.zoom;
        }
    }
}

pub struct CameraPlugin(pub (u32, u32));

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Look::sector(self.0)).add_systems(
            Update,
            (
                daylight,
                pan_keys.in_set(frame::Menus),
                mouse.in_set(frame::Control),
                apply,
            )
                .chain()
                .run_if(in_state(AppState::Editor)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zoom_about_a_point_keeps_it_there() {
        let mut look = Look::sector((51, 42));
        let window = Vec2::new(1600.0, 1000.0);
        let pointer = Vec2::new(1200.0, 300.0);
        let held = look.under(pointer, window);
        look.zoom_about(1.5, pointer, window);
        assert!((look.under(pointer, window) - held).length() < 1e-6);
        assert!((look.zoom - 1.5).abs() < 1e-6);
        // Held within the range.
        look.zoom_about(100.0, pointer, window);
        assert!((look.zoom - *ZOOM.end()).abs() < 1e-6);
    }
}
