//! Only the surface changes presence. Keep underlying lists and hit targets in place.
use super::*;
use rune::{Align, Curve, Easing, Side, Transition, Vec2};

const OUT: Easing = Easing::cubic(0.23, 1., 0.32, 1.);
const DRAWER: Easing = Easing::cubic(0.32, 0.72, 0., 1.);
const FADE: Curve = Curve::tween(0.10, OUT);

// Rune holds nonessential loops at their rest angle under reduced motion.
pub(super) fn spin(icon: El) -> El {
    icon.looping(rune::LoopSpec::rotation(1.5).fps(30.))
}

pub(super) fn animate(tx: &mut Tx) {
    tx.animated();
    tx.motion_curve(rune::Anim::INSTANT);
}

pub(super) fn pointer(tx: &mut Tx) {
    if tx.press_point().is_some() {
        animate(tx);
    } else {
        tx.instant();
    }
}

pub(super) fn dialog(d: Option<Dialog>) -> bool {
    matches!(
        d,
        Some(
            Dialog::Create
                | Dialog::Edit
                | Dialog::Delete
                | Dialog::ResetSettings
                | Dialog::DiagnosticLog
                | Dialog::AlbumMenu
        )
    )
}

pub(super) enum Surface {
    Queue,
    Message,
    Dialog,
    Scrim,
    Menu(&'static str),
}

impl Surface {
    pub fn apply(self, node: El, reduced: bool) -> El {
        if reduced {
            return node
                .transition(Transition::opacity())
                .transition_motion(FADE, FADE);
        }
        let (effect, enter, exit, ease) = match self {
            Self::Queue => (
                Transition::offset(20., 0.).combined(Transition::opacity()),
                0.25,
                0.20,
                DRAWER,
            ),
            Self::Message => (
                Transition::offset(0., 8.).combined(Transition::opacity()),
                0.20,
                0.16,
                OUT,
            ),
            Self::Dialog => (Transition::scale(0.97), 0.22, 0.20, OUT),
            Self::Scrim => (Transition::opacity(), 0.16, 0.16, OUT),
            Self::Menu(key) => {
                let (side, align) =
                    rune::memo::anchor_placement(key).unwrap_or((Side::Bottom, Align::End));
                let x = match align {
                    Align::Start => 0.,
                    Align::Center => 0.5,
                    Align::End => 1.,
                };
                let origin = Vec2::new(x, f32::from(side == Side::Top));
                (Transition::scale_anchor(0.97, origin), 0.16, 0.15, OUT)
            }
        };
        node.transition(effect)
            .transition_motion(Curve::tween(enter, ease), Curve::tween(exit, ease))
    }
}

pub(super) fn confirmation(reduced: bool) -> Curve {
    if reduced {
        FADE
    } else {
        Curve::tween(0.25, OUT)
    }
}
