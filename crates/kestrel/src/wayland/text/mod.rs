mod compose;
mod grab;
mod input_method;
mod input_mode;
mod popup;
mod text_input;
mod virtual_keyboard;

use wayland_protocols::wp::text_input::zv3::server::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use wayland_protocols_misc::zwp_input_method_v2::server::zwp_input_method_manager_v2::ZwpInputMethodManagerV2;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use wayland_server::DisplayHandle;

use kestrel_protocols::input_mode::server::kestrel_input_mode_manager_v1::KestrelInputModeManagerV1;
use kestrel_protocols::input_mode::server::kestrel_input_mode_v1::KestrelInputModeV1;

use crate::Error;
use crate::state::State;

use compose::Compose;
pub(crate) use input_method::Method;
pub(crate) use input_mode::Pointing;
use input_mode::Posture;
pub(crate) use popup::InputPopup;
pub(crate) use text_input::TextInput;
pub(crate) use virtual_keyboard::VirtualKeyboard;

pub(crate) struct Text {
    pub(crate) compose: Compose,
    pub(crate) grabbed: Vec<u32>,
    pub(crate) inputs: Vec<TextInput>,
    pub(crate) methods: Vec<Method>,
    pub(crate) popups: Vec<InputPopup>,
    pub(crate) virtual_keyboards: Vec<VirtualKeyboard>,
    pub(crate) agent_keymap: Option<wayland_server::backend::ObjectId>,
    pub(crate) borrowed_keymap: Option<wayland_server::backend::ObjectId>,
    pub(crate) input_modes: Vec<KestrelInputModeV1>,
    pub(crate) pointing: Pointing,
    pub(crate) posture: Posture,
}

impl Text {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            compose: Compose::new()?,
            grabbed: Vec::new(),
            inputs: Vec::new(),
            methods: Vec::new(),
            popups: Vec::new(),
            virtual_keyboards: Vec::new(),
            agent_keymap: None,
            borrowed_keymap: None,
            input_modes: Vec::new(),
            pointing: Pointing::default(),
            posture: Posture::default(),
        })
    }
}

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, ZwpTextInputManagerV3, ()>(2, ());
    display.create_global::<State, ZwpInputMethodManagerV2, ()>(1, ());
    display.create_global::<State, ZwpVirtualKeyboardManagerV1, ()>(1, ());
    display.create_global::<State, KestrelInputModeManagerV1, ()>(8, ());
}
