use input::event::pointer::ButtonState;
use input::event::tablet_tool::{
    ProximityState, TabletToolEvent, TabletToolEventTrait, TabletToolType, TipState,
};

use crate::backend::{Event, PenEvent, PenTool};

pub(super) fn translate_pen(event: TabletToolEvent, events: &mut Vec<Event>) {
    let place = |event: &dyn TabletToolEventTrait| (event.x_transformed(1), event.y_transformed(1));
    events.push(Event::Pen(match event {
        TabletToolEvent::Proximity(near) => match near.proximity_state() {
            ProximityState::In => {
                let tool = near.tool();
                let (x, y) = place(&near);
                PenEvent::Near {
                    time: near.time(),
                    tool: PenTool {
                        serial: tool.serial(),
                        eraser: tool.tool_type() == Some(TabletToolType::Eraser),
                    },
                    x,
                    y,
                    pressure: near.pressure(),
                }
            }
            ProximityState::Out => PenEvent::Far { time: near.time() },
        },
        TabletToolEvent::Axis(axis) => {
            let (x, y) = place(&axis);
            PenEvent::Motion {
                time: axis.time(),
                x,
                y,
                pressure: axis.pressure(),
            }
        }
        TabletToolEvent::Tip(tip) => PenEvent::Tip {
            time: tip.time(),
            down: tip.tip_state() == TipState::Down,
        },
        TabletToolEvent::Button(button) => PenEvent::Button {
            time: button.time(),
            button: button.button(),
            pressed: button.button_state() == ButtonState::Pressed,
        },
        _ => return,
    }));
}
