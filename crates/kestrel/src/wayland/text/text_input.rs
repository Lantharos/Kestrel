use wayland_protocols::wp::text_input::zv3::server::{
    zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
    zwp_text_input_v3::{self, ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3},
};
use wayland_server::backend::ObjectId;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::state::State;
use crate::wayland::text::Text;

const LONGEST_SURROUNDING: usize = 4000;

type Preedit = (String, i32, i32);

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Field {
    pub(crate) enabled: bool,
    pub(crate) surrounding: Option<(String, i32, i32)>,
    pub(crate) cause: Option<ChangeCause>,
    pub(crate) content: Option<(ContentHint, ContentPurpose)>,
    pub(crate) cursor: Option<(i32, i32, i32, i32)>,
}

impl Field {
    pub(super) fn secret(&self) -> bool {
        matches!(
            self.content,
            Some((_, ContentPurpose::Password | ContentPurpose::Pin))
        )
    }
}

pub(crate) struct TextInput {
    pub(crate) resource: ZwpTextInputV3,
    pub(crate) focus: Option<ObjectId>,
    agent: bool,
    on_agent_seat: bool,
    agent_seat: bool,
    pending: Field,
    enabling: bool,
    composing: Option<Preedit>,
    pub(crate) current: Field,
    pub(crate) commits: u32,
}

impl Text {
    pub(crate) fn settle_inputs(&mut self, client: &ObjectId, settles: bool) {
        for input in self
            .inputs
            .iter_mut()
            .filter(|input| input.on_agent_seat && input.resource.id().same_client_as(client))
        {
            input.agent_seat = !settles;
            input.agent = !settles;
        }
    }
}

impl TextInput {
    fn active(&self) -> bool {
        self.focus.is_some() && self.current.enabled
    }

    fn acknowledge(&self) {
        if let Some((text, begin, end)) = &self.composing {
            self.resource
                .preedit_string(Some(text.clone()), *begin, *end);
        }
        self.resource.done(self.commits);
    }
}

impl GlobalDispatch<ZwpTextInputManagerV3, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpTextInputManagerV3>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwpTextInputManagerV3, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpTextInputManagerV3,
        request: zwp_text_input_manager_v3::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_text_input_manager_v3::Request::GetTextInput { id, seat } = request {
            let resource = data_init.init(id, ());
            let on_agent_seat = seat.data::<crate::wayland::seat::tandem::Agent>().is_some();
            let agent_seat = on_agent_seat && !state.seat.settled_on_agent(&resource.id());
            let mut input = TextInput {
                resource: resource.clone(),
                agent: agent_seat || state.seat.borrowed_by_agent(&resource.id()),
                on_agent_seat,
                agent_seat,
                focus: None,
                pending: Field::default(),
                enabling: false,
                composing: None,
                current: Field::default(),
                commits: 0,
            };
            let target = if input.agent {
                state.remote.agent.keyboard.as_ref()
            } else {
                state
                    .seat
                    .keyboard_focus
                    .as_ref()
                    .filter(|id| !state.seat.borrowed_by_agent(id))
            };
            if let Some(focus) = target.cloned()
                && focus.same_client_as(&input.resource.id())
                && let Some(surface) = state.surfaces.get(&focus)
            {
                input.resource.enter(&surface.resource);
                input.focus = Some(focus);
            }
            state.text.inputs.push(input);
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpTextInputV3,
        request: zwp_text_input_v3::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(input) = state
            .text
            .inputs
            .iter_mut()
            .find(|input| &input.resource == resource)
        else {
            return;
        };
        match request {
            zwp_text_input_v3::Request::Enable => {
                input.enabling = true;
                input.pending = Field {
                    enabled: true,
                    ..Field::default()
                };
            }
            zwp_text_input_v3::Request::Disable => {
                input.enabling = false;
                input.pending.enabled = false;
            }
            zwp_text_input_v3::Request::SetSurroundingText {
                text,
                cursor,
                anchor,
            } => {
                input.pending.surrounding =
                    (text.len() <= LONGEST_SURROUNDING).then_some((text, cursor, anchor));
            }
            zwp_text_input_v3::Request::SetTextChangeCause { cause } => {
                input.pending.cause = known(cause);
            }
            zwp_text_input_v3::Request::SetContentType { hint, purpose } => {
                input.pending.content = Some((
                    known(hint).unwrap_or(ContentHint::None),
                    known(purpose).unwrap_or(ContentPurpose::Normal),
                ));
            }
            zwp_text_input_v3::Request::SetCursorRectangle {
                x,
                y,
                width,
                height,
            } => input.pending.cursor = Some((x, y, width, height)),
            zwp_text_input_v3::Request::Commit => {
                input.commits = input.commits.wrapping_add(1);
                let enabling = std::mem::take(&mut input.enabling);
                if input.focus.is_none() {
                    input.pending = Field::default();
                    return;
                }
                let was_enabled = input.current.enabled && !enabling;
                if enabling || !input.pending.enabled {
                    input.composing = None;
                }
                let caret_moved = input.pending.cursor != input.current.cursor;
                input.current = input.pending.clone();
                input.pending.cause = None;
                let enabled = input.current.enabled;
                if enabled {
                    input.acknowledge();
                }
                state.damaged |= !state.text.popups.is_empty();
                let agent = input.agent;
                state.field_committed(resource.id(), was_enabled, enabled, agent);
                if agent {
                    return;
                }
                state.lift_for_text();
                if caret_moved && enabled {
                    state.follow_caret(resource);
                }
            }
            zwp_text_input_v3::Request::SetAvailableActions { available_actions } => {
                let valid = available_actions.is_empty()
                    || available_actions
                        == u32::from(zwp_text_input_v3::Action::Submit).to_ne_bytes();
                if !valid {
                    resource.post_error(
                        zwp_text_input_v3::Error::InvalidAction,
                        "invalid or repeated input action",
                    );
                }
            }
            zwp_text_input_v3::Request::ShowInputPanel
            | zwp_text_input_v3::Request::HideInputPanel => {
                let Some(focus) = input.focus.clone() else {
                    return;
                };
                if state.seat.keyboard_focus.as_ref() == Some(&focus)
                    && (!state.lock.locked || state.lock.surface(&focus).is_some())
                    && state
                        .active_text_input()
                        .and_then(|active| active.focus.as_ref())
                        == Some(&focus)
                {
                    state.request_input_panel(matches!(
                        request,
                        zwp_text_input_v3::Request::ShowInputPanel
                    ));
                }
            }
            zwp_text_input_v3::Request::Destroy => state.forget_text_input(resource),
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        resource: &ZwpTextInputV3,
        _: &(),
    ) {
        state.forget_text_input(resource);
    }
}

fn known<T>(value: WEnum<T>) -> Option<T> {
    match value {
        WEnum::Value(value) => Some(value),
        WEnum::Unknown(_) => None,
    }
}

impl State {
    pub(crate) fn active_text_input(&self) -> Option<&TextInput> {
        self.field_for(false)
    }

    pub(super) fn field_for(&self, agent: bool) -> Option<&TextInput> {
        self.text
            .inputs
            .iter()
            .find(|input| input.agent == agent && input.active())
    }

    fn field_committed(&mut self, input: ObjectId, was_enabled: bool, enabled: bool, agent: bool) {
        let active = self
            .field_for(agent)
            .is_some_and(|active| active.resource.id() == input);
        match (was_enabled, enabled) {
            (false, true) if active => self.activate_methods(agent),
            (true, false) => self.deactivate_methods(agent),
            (true, true) if active => self.update_methods(agent),
            _ => {}
        }
        if !agent {
            self.secret_field_changed();
        }
    }

    fn follow_caret(&mut self, resource: &ZwpTextInputV3) {
        let Some((focus, (x, y, width, height))) = self
            .text
            .inputs
            .iter()
            .find(|input| &input.resource == resource)
            .and_then(|input| Some((input.focus.clone()?, input.current.cursor?)))
        else {
            return;
        };
        if let Some(origin) = self.global_origin(&focus) {
            self.caret_moved((
                f64::from(origin.0 + x) + f64::from(width) / 2.0,
                f64::from(origin.1 + y) + f64::from(height) / 2.0,
            ));
        }
    }

    fn secret_field_changed(&mut self) {
        let secret = self
            .active_text_input()
            .is_some_and(|input| input.current.secret());
        self.input_sources.secret_field(secret);
    }

    fn forget_text_input(&mut self, resource: &ZwpTextInputV3) {
        let Some(input) = self.text.inputs.iter().find(|i| &i.resource == resource) else {
            return;
        };
        let agent = input.agent;
        let active = input.active();
        self.text.inputs.retain(|input| &input.resource != resource);
        if active {
            self.deactivate_methods(agent);
        }
        if !agent {
            self.secret_field_changed();
            self.lift_for_text();
        }
    }

    pub(crate) fn text_focus_moved(&mut self, from: Option<&ObjectId>, to: Option<&ObjectId>) {
        self.move_field(false, from, to)
    }
    pub(crate) fn agent_text_focus(&mut self, to: Option<&ObjectId>) {
        let from = self.remote.agent.keyboard.clone();
        self.move_field(true, from.as_ref(), to)
    }
    fn move_field(&mut self, agent: bool, from: Option<&ObjectId>, to: Option<&ObjectId>) {
        let was_active = self.field_for(agent).is_some();
        for input in &mut self.text.inputs {
            let borrowed = self.seat.borrowed_by_agent(&input.resource.id());
            if input.agent_seat != (agent && !borrowed) || (!agent && borrowed) {
                continue;
            }
            if input.focus.is_some() && input.focus.as_ref() == from {
                if let Some(surface) = from.and_then(|from| self.surfaces.get(from)) {
                    input.resource.leave(&surface.resource);
                }
                input.focus = None;
                input.current = Field::default();
                input.pending = Field::default();
                input.enabling = false;
                input.composing = None;
            }
            if let Some(to) = to
                && (agent || !self.seat.borrowed_by_agent(to))
                && to.same_client_as(&input.resource.id())
                && let Some(surface) = self.surfaces.get(to)
            {
                input.agent = agent;
                input.resource.enter(&surface.resource);
                input.focus = Some(to.clone());
            }
        }
        if was_active {
            self.deactivate_methods(agent);
        }
        if !agent {
            self.secret_field_changed();
            self.lift_for_text();
        }
    }

    pub(crate) fn send_to_field(
        &mut self,
        agent: bool,
        preedit: Option<Preedit>,
        delete: Option<(u32, u32)>,
        commit: Option<String>,
    ) {
        let Some(input) = self
            .text
            .inputs
            .iter_mut()
            .find(|input| input.agent == agent && input.active())
        else {
            return;
        };
        let resource = &input.resource;
        let composing = preedit.filter(|(text, ..)| !text.is_empty());
        if composing.is_none() {
            if input.composing.is_some() {
                resource.preedit_string(None, 0, 0);
            } else if delete.is_none() && commit.is_none() {
                return;
            }
        }
        input.composing = composing;
        if let Some((before, after)) = delete {
            resource.delete_surrounding_text(before, after);
        }
        if commit.is_some() {
            resource.commit_string(commit);
        }
        input.acknowledge();
    }
}
