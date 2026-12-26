use wayland_protocols::wp::color_representation::v1::server::{
    wp_color_representation_manager_v1::{self, WpColorRepresentationManagerV1},
    wp_color_representation_surface_v1::{
        self, AlphaMode, ChromaLocation, Coefficients, Error, Range, WpColorRepresentationSurfaceV1,
    },
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::render::texture::{Coding, Matrix};
use crate::state::State;
use crate::surface::StatedColor;

const VIDEO: [(Coefficients, Matrix); 3] = [
    (Coefficients::Bt601, Matrix::Bt601),
    (Coefficients::Bt709, Matrix::Bt709),
    (Coefficients::Bt2020, Matrix::Bt2020),
];

fn stated(coefficients: Coefficients, range: Range) -> Option<StatedColor> {
    if coefficients == Coefficients::Identity {
        return (range == Range::Full).then_some(StatedColor::Rgb);
    }
    let (_, matrix) = VIDEO
        .into_iter()
        .find(|(known, _)| *known == coefficients)?;
    Some(StatedColor::Video(Coding {
        matrix,
        full_range: range == Range::Full,
    }))
}

fn chroma_offset(location: ChromaLocation) -> Option<[f32; 2]> {
    Some(match location {
        ChromaLocation::Type0 => [0.0, 0.5],
        ChromaLocation::Type1 => [0.5, 0.5],
        ChromaLocation::Type2 => [0.0, 0.0],
        ChromaLocation::Type3 => [0.5, 0.0],
        ChromaLocation::Type4 => [0.0, 1.0],
        ChromaLocation::Type5 => [0.5, 1.0],
        _ => return None,
    })
}

impl GlobalDispatch<WpColorRepresentationManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpColorRepresentationManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(resource, ());
        manager.supported_alpha_mode(AlphaMode::PremultipliedElectrical);
        manager.supported_coefficients_and_ranges(Coefficients::Identity, Range::Full);
        for (coefficients, _) in VIDEO {
            for range in [Range::Limited, Range::Full] {
                manager.supported_coefficients_and_ranges(coefficients, range);
            }
        }
        manager.done();
    }
}

impl Dispatch<WpColorRepresentationManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &WpColorRepresentationManagerV1,
        request: wp_color_representation_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let wp_color_representation_manager_v1::Request::GetSurface { id, surface } = request
        else {
            return;
        };
        let representation = data_init.init(id, surface.id());
        let Some(surface) = state.surfaces.get_mut(&surface.id()) else {
            return;
        };
        if surface.representation.is_some() {
            manager.post_error(
                wp_color_representation_manager_v1::Error::SurfaceExists,
                "the surface already has a color representation",
            );
            return;
        }
        surface.representation = Some(representation);
    }
}

impl Dispatch<WpColorRepresentationSurfaceV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        representation: &WpColorRepresentationSurfaceV1,
        request: wp_color_representation_surface_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use wp_color_representation_surface_v1::Request;
        if matches!(request, Request::Destroy) {
            return;
        }
        let Some(surface) = state.surfaces.get_mut(surface) else {
            representation.post_error(Error::Inert, "the surface is gone");
            return;
        };
        match request {
            Request::SetAlphaMode { alpha_mode }
                if alpha_mode != WEnum::Value(AlphaMode::PremultipliedElectrical) =>
            {
                representation.post_error(Error::AlphaMode, "unsupported alpha mode");
            }
            Request::SetCoefficientsAndRange {
                coefficients,
                range,
            } => {
                let known = match (coefficients, range) {
                    (WEnum::Value(coefficients), WEnum::Value(range)) => {
                        stated(coefficients, range)
                    }
                    _ => None,
                };
                match known {
                    Some(color) => surface.pending.color = Some(Some(color)),
                    None => representation.post_error(
                        Error::Coefficients,
                        "unsupported matrix coefficients and range",
                    ),
                }
            }
            Request::SetChromaLocation { chroma_location } => {
                match chroma_location.into_result().ok().and_then(chroma_offset) {
                    Some(offset) => surface.pending.chroma_offset = Some(Some(offset)),
                    None => {
                        representation.post_error(Error::ChromaLocation, "unknown chroma location");
                    }
                }
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        representation: &WpColorRepresentationSurfaceV1,
        surface: &ObjectId,
    ) {
        if let Some(surface) = state.surfaces.get_mut(surface)
            && surface
                .representation
                .take_if(|known| known == representation)
                .is_some()
        {
            surface.pending.color = Some(None);
            surface.pending.chroma_offset = Some(None);
        }
    }
}
