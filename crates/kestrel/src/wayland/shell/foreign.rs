use wayland_protocols::xdg::foreign::zv2::server::{
    zxdg_exported_v2::{self, ZxdgExportedV2},
    zxdg_exporter_v2::{self, ZxdgExporterV2},
    zxdg_imported_v2::{self, ZxdgImportedV2},
    zxdg_importer_v2::{self, ZxdgImporterV2},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::activation::random_token;
use crate::state::State;

struct Export {
    resource: ZxdgExportedV2,
    handle: String,
    window: ObjectId,
}

struct Import {
    resource: ZxdgImportedV2,
    export: ObjectId,
    window: ObjectId,
    child: Option<ObjectId>,
}

#[derive(Default)]
pub(crate) struct Foreign {
    exports: Vec<Export>,
    imports: Vec<Import>,
}

pub(super) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, ZxdgExporterV2, ()>(1, ());
    display.create_global::<State, ZxdgImporterV2, ()>(1, ());
}

impl State {
    fn set_foreign_parent(&mut self, imported: &ZxdgImportedV2, child: Option<ObjectId>) {
        let Some(import) = self
            .foreign
            .imports
            .iter_mut()
            .find(|import| import.resource == *imported)
        else {
            return;
        };
        let parent = import.window.clone();
        let previous = std::mem::replace(&mut import.child, child.clone());
        if previous != child {
            self.leave_foreign_parent(previous, &parent);
        }
        if let Some(child) = child {
            self.set_parent(&child, Some(parent));
        }
    }

    fn leave_foreign_parent(&mut self, child: Option<ObjectId>, parent: &ObjectId) {
        if let Some(child) = child
            && self
                .windows
                .window(&child)
                .is_some_and(|window| window.parent.as_ref() == Some(parent))
        {
            self.set_parent(&child, None);
        }
    }

    fn end_exports(&mut self, ended: impl Fn(&Export) -> bool) {
        for export in self
            .foreign
            .exports
            .extract_if(.., |export| ended(export))
            .collect::<Vec<_>>()
        {
            let revoked: Vec<Import> = self
                .foreign
                .imports
                .extract_if(.., |import| import.export == export.resource.id())
                .collect();
            for import in revoked {
                import.resource.destroyed();
                self.leave_foreign_parent(import.child, &import.window);
            }
        }
    }

    pub(crate) fn foreign_forget(&mut self, window: &ObjectId) {
        self.end_exports(|export| export.window == *window);
    }
}

impl GlobalDispatch<ZxdgExporterV2, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZxdgExporterV2>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZxdgExporterV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        exporter: &ZxdgExporterV2,
        request: zxdg_exporter_v2::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let zxdg_exporter_v2::Request::ExportToplevel { id, surface } = request else {
            return;
        };
        let resource = data_init.init(id, ());
        let window = surface.id();
        if state.windows.window(&window).is_none() {
            exporter.post_error(
                zxdg_exporter_v2::Error::InvalidSurface,
                "the surface is not a toplevel",
            );
            return;
        }
        let handle = random_token(u64::from(state.next_serial()));
        resource.handle(handle.clone());
        state.foreign.exports.push(Export {
            resource,
            handle,
            window,
        });
    }
}

impl Dispatch<ZxdgExportedV2, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZxdgExportedV2,
        _: zxdg_exported_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, exported: &ZxdgExportedV2, _: &()) {
        state.end_exports(|export| export.resource == *exported);
    }
}

impl GlobalDispatch<ZxdgImporterV2, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZxdgImporterV2>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZxdgImporterV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZxdgImporterV2,
        request: zxdg_importer_v2::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let zxdg_importer_v2::Request::ImportToplevel { id, handle } = request else {
            return;
        };
        let resource = data_init.init(id, ());
        let foreign = &mut state.foreign;
        match foreign
            .exports
            .iter()
            .find(|export| export.handle == handle)
        {
            Some(export) => foreign.imports.push(Import {
                resource,
                export: export.resource.id(),
                window: export.window.clone(),
                child: None,
            }),
            None => resource.destroyed(),
        }
    }
}

impl Dispatch<ZxdgImportedV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        imported: &ZxdgImportedV2,
        request: zxdg_imported_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let zxdg_imported_v2::Request::SetParentOf { surface } = request else {
            return;
        };
        let child = surface.id();
        if state.windows.window(&child).is_none() {
            imported.post_error(
                zxdg_imported_v2::Error::InvalidSurface,
                "the surface is not a toplevel",
            );
            return;
        }
        state.set_foreign_parent(imported, Some(child));
    }

    fn destroyed(state: &mut Self, _: ClientId, imported: &ZxdgImportedV2, _: &()) {
        state.set_foreign_parent(imported, None);
        state
            .foreign
            .imports
            .retain(|import| import.resource != *imported);
    }
}
