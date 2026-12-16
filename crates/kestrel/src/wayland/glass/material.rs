use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use kestrel_protocols::glass::server::{
    kestrel_glass_manager_v1::{self, KestrelGlassManagerV1},
    kestrel_glass_v1::{self, KestrelGlassV1},
};

use crate::rect::Rect;
use crate::render::Material;
use crate::settings::{GlassChoice, Scheme};
use crate::state::State;
use crate::surface::{Corner, Outline};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlassRole {
    Window,
    Transient,
    Taskbar,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Preference {
    User,
    Fixed(Material),
}

pub(crate) struct Glass {
    resource: KestrelGlassV1,
    role: GlassRole,
    preference: Preference,
    pub(crate) scheme: Option<Scheme>,
}

impl State {
    pub(crate) fn glass_material(&self, glass: Option<&Glass>) -> Material {
        let (role, preference) = glass.map_or((GlassRole::Window, Preference::User), |glass| {
            (glass.role, glass.preference)
        });
        match preference {
            Preference::Fixed(material) => material,
            Preference::User => match role {
                GlassRole::Window => self.glass_choice.window,
                GlassRole::Transient => self.glass_choice.transient,
                GlassRole::Taskbar => self.glass_choice.taskbar,
            },
        }
    }

    pub(crate) fn glass_choice_changed(&mut self, choice: GlassChoice) {
        if choice == self.glass_choice {
            return;
        }
        let before: Vec<(ObjectId, Material)> = self
            .surfaces
            .iter()
            .filter(|(_, surface)| surface.glass.is_some())
            .map(|(id, surface)| (id.clone(), self.glass_material(surface.glass.as_ref())))
            .collect();
        self.glass_choice = choice;
        for (surface, material) in &before {
            let now = self.glass_material(self.surfaces[surface].glass.as_ref());
            if now != *material {
                self.announce_material(surface);
            }
        }
        for output in &mut self.outputs {
            output.damage_all();
        }
        self.damaged = true;
    }

    fn announce_material(&mut self, surface: &ObjectId) {
        let Some(known) = self.surfaces.get(surface) else {
            return;
        };
        let material = self.glass_material(known.glass.as_ref());
        if let Some(glass) = &known.glass {
            glass.resource.material(match material {
                Material::Luca => kestrel_glass_v1::Material::Luca,
                Material::Maris => kestrel_glass_v1::Material::Maris,
                Material::Rina => kestrel_glass_v1::Material::Rina,
            });
        }
        self.damaged = true;
    }
}

impl GlobalDispatch<KestrelGlassManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelGlassManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<KestrelGlassManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &KestrelGlassManagerV1,
        request: kestrel_glass_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_glass_manager_v1::Request::GetGlass { id, surface } = request {
            let resource = data_init.init(id, surface.id());
            let Some(known) = state.surfaces.get_mut(&surface.id()) else {
                return;
            };
            if known.glass.is_some() {
                manager.post_error(
                    kestrel_glass_manager_v1::Error::GlassExists,
                    "the surface already has glass",
                );
                return;
            }
            known.glass = Some(Glass {
                resource,
                role: GlassRole::Window,
                preference: Preference::User,
                scheme: None,
            });
            state.announce_material(&surface.id());
        }
    }
}

impl Dispatch<KestrelGlassV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelGlassV1,
        request: kestrel_glass_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_glass_v1::Request::SetCorners { corners } = request {
            if let Some(known) = state.surfaces.get_mut(surface) {
                known.pending.corners = Some(parse_corners(&corners));
            }
            return;
        }
        if let kestrel_glass_v1::Request::SetOutlines { outlines } = request {
            if let Some(known) = state.surfaces.get_mut(surface) {
                known.pending.outlines = Some(parse_outlines(&outlines));
            }
            return;
        }
        let Some(glass) = state
            .surfaces
            .get_mut(surface)
            .and_then(|known| known.glass.as_mut())
        else {
            return;
        };
        match request {
            kestrel_glass_v1::Request::SetRole { role } => {
                glass.role = match role.into_result() {
                    Ok(kestrel_glass_v1::Role::Transient) => GlassRole::Transient,
                    Ok(kestrel_glass_v1::Role::Taskbar) => GlassRole::Taskbar,
                    _ => GlassRole::Window,
                };
            }
            kestrel_glass_v1::Request::SetScheme { scheme } => {
                glass.scheme = match scheme.into_result() {
                    Ok(kestrel_glass_v1::Scheme::Light) => Some(Scheme::Light),
                    Ok(kestrel_glass_v1::Scheme::Dark) => Some(Scheme::Dark),
                    _ => None,
                };
                state.damaged = true;
                return;
            }
            kestrel_glass_v1::Request::SetPreference { preference } => {
                glass.preference = match preference.into_result() {
                    Ok(kestrel_glass_v1::Preference::Luca) => Preference::Fixed(Material::Luca),
                    Ok(kestrel_glass_v1::Preference::Maris) => Preference::Fixed(Material::Maris),
                    Ok(kestrel_glass_v1::Preference::Rina) => Preference::Fixed(Material::Rina),
                    _ => Preference::User,
                };
            }
            _ => return,
        }
        state.announce_material(surface);
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &KestrelGlassV1, surface: &ObjectId) {
        if let Some(known) = state.surfaces.get_mut(surface) {
            known.glass = None;
            state.damaged = true;
        }
    }
}

fn parse_corners(bytes: &[u8]) -> Vec<Corner> {
    let (entries, _) = bytes.as_chunks::<24>();
    entries
        .iter()
        .map(|entry| {
            let (values, _) = entry.as_chunks::<4>();
            let value = |index: usize| i32::from_ne_bytes(values[index]);
            Corner {
                rect: Rect::new(value(0), value(1), value(2), value(3)),
                radius: value(4) as f32,
                round: value(5) == 1,
            }
        })
        .collect()
}

fn parse_outlines(bytes: &[u8]) -> Vec<Outline> {
    let (entries, _) = bytes.as_chunks::<20>();
    entries
        .iter()
        .map(|entry| {
            let (values, _) = entry.as_chunks::<4>();
            let value = |index: usize| i32::from_ne_bytes(values[index]);
            Outline {
                rect: Rect::new(value(0), value(1), value(2), value(3)),
                shade: value(4) as f32 / 1000.0,
            }
        })
        .collect()
}
