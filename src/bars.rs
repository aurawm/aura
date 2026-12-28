//! ext-workspace. Bars show the workspaces and switch between them.
//!
//! Every screen has a group of workspaces: those that are on it, or were last. A
//! workspace moves to another group when it is shown on another screen. Empty ones
//! that are not on a screen count as hidden, so that a bar only shows what is used.

use smithay::output::Output;
use smithay::reexports::wayland_protocols::ext::workspace::v1::server::{
    ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1, GroupCapabilities},
    ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1, State, WorkspaceCapabilities},
    ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
};
use smithay::reexports::wayland_server::backend::{ClientId, InvalidId};
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use crate::config::WORKSPACES;
use crate::sandbox::is_trusted;
use crate::state::Aura;

/// A program that wants to know about the workspaces.
#[derive(Debug)]
pub struct Bar {
    manager: ExtWorkspaceManagerV1,
    groups: Vec<Group>,
    workspaces: Vec<Entry>,
    /// Workspaces it asked for. They are shown once it says that this was all.
    wanted: Vec<usize>,
}

#[derive(Debug)]
struct Group {
    object: ExtWorkspaceGroupHandleV1,
    output: Output,
}

#[derive(Debug)]
struct Entry {
    object: ExtWorkspaceHandleV1,
    /// What the program was told last.
    told: Facts,
}

#[derive(Debug, Default, Clone, PartialEq)]
struct Facts {
    /// Where it is. `None` while there are no screens.
    output: Option<Output>,
    /// `None` if nothing was said about it yet.
    state: Option<State>,
}

/// What belongs to the object of a workspace.
pub struct WorkspaceData {
    manager: ExtWorkspaceManagerV1,
    index: usize,
}

pub fn announce(display: &DisplayHandle) {
    display.create_global::<Aura, ExtWorkspaceManagerV1, _>(1, ());
}

impl Bar {
    /// Says what is different from the last time.
    fn update(
        &mut self,
        display: &DisplayHandle,
        outputs: &[Output],
        workspaces: &[Facts],
    ) -> Result<(), InvalidId> {
        let manager = &self.manager;
        let client = display.get_client(manager.id())?;
        let mut changed = false;

        for output in outputs {
            if self.groups.iter().any(|group| group.output == *output) {
                continue;
            }
            let object = client.create_resource::<ExtWorkspaceGroupHandleV1, _, Aura>(
                display,
                manager.version(),
                (),
            )?;
            manager.workspace_group(&object);
            object.capabilities(GroupCapabilities::empty());
            for bound in output.client_outputs(&client) {
                object.output_enter(&bound);
            }
            self.groups.push(Group {
                object,
                output: output.clone(),
            });
            changed = true;
        }

        for index in self.workspaces.len()..workspaces.len() {
            let data = WorkspaceData {
                manager: manager.clone(),
                index,
            };
            let object = client.create_resource::<ExtWorkspaceHandleV1, _, Aura>(
                display,
                manager.version(),
                data,
            )?;
            let name = (index + 1).to_string();
            manager.workspace(&object);
            object.id(name.clone());
            object.name(name);
            object.coordinates((index as u32).to_ne_bytes().to_vec());
            object.capabilities(WorkspaceCapabilities::Activate);
            self.workspaces.push(Entry {
                object,
                told: Facts::default(),
            });
        }

        let groups = &self.groups;
        let group_on = |output: &Option<Output>| {
            let output = output.as_ref()?;
            Some(&groups.iter().find(|group| group.output == *output)?.object)
        };
        for (entry, now) in self.workspaces.iter_mut().zip(workspaces) {
            if entry.told == *now {
                continue;
            }
            if entry.told.output != now.output {
                if let Some(group) = group_on(&entry.told.output) {
                    group.workspace_leave(&entry.object);
                }
                if let Some(group) = group_on(&now.output) {
                    group.workspace_enter(&entry.object);
                }
            }
            if entry.told.state != now.state
                && let Some(state) = now.state
            {
                entry.object.state(state);
            }
            entry.told = now.clone();
            changed = true;
        }

        for gone in (self.groups).extract_if(.., |group| !outputs.contains(&group.output)) {
            for bound in gone.output.client_outputs(&client) {
                gone.object.output_leave(&bound);
            }
            gone.object.removed();
            changed = true;
        }
        if changed {
            manager.done();
        }
        Ok(())
    }
}

impl Aura {
    /// Tells bars what has changed about the workspaces.
    pub fn update_bars(&mut self) {
        if self.bars.is_empty() {
            return;
        }
        let outputs: Vec<_> = (0..self.shell.screens().len())
            .filter_map(|screen| self.output_on(screen).cloned())
            .collect();
        let workspaces: Vec<_> = (0..WORKSPACES)
            .map(|index| {
                let workspace = self.shell.workspace(index);
                let mut state = match (workspace.is_shown, workspace.is_empty) {
                    (true, _) => State::Active,
                    (false, true) => State::Hidden,
                    (false, false) => State::empty(),
                };
                state.set(State::Urgent, self.calls_from(index));
                Facts {
                    output: self.output_on(workspace.screen).cloned(),
                    state: Some(state),
                }
            })
            .collect();
        // One that cannot be reached is about to be removed.
        for bar in &mut self.bars {
            let _ = bar.update(&self.display, &outputs, &workspaces);
        }
    }

    /// Has to be called when a program learns about an output, since it may have
    /// heard of the workspaces on it before.
    pub fn introduce_output(&mut self, output: &Output, bound: &WlOutput) {
        for bar in &self.bars {
            let group = bar.groups.iter().find(|group| group.output == *output);
            if let Some(group) = group.filter(|_| bar.manager.id().same_client_as(&bound.id())) {
                group.object.output_enter(bound);
                bar.manager.done();
            }
        }
    }
}

impl GlobalDispatch<ExtWorkspaceManagerV1, ()> for Aura {
    fn bind(
        state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<ExtWorkspaceManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        state.bars.push(Bar {
            manager: data_init.init(manager, ()),
            groups: Vec::new(),
            workspaces: Vec::new(),
            wanted: Vec::new(),
        });
        // Not later, because some programs only wait for the answer to this.
        state.update_bars();
    }

    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ExtWorkspaceManagerV1, ()> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        manager: &ExtWorkspaceManagerV1,
        request: ext_workspace_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use ext_workspace_manager_v1::Request as Asked;
        match request {
            Asked::Commit => {
                let bar = state.bars.iter_mut().find(|bar| bar.manager == *manager);
                let wanted = bar.map(|bar| std::mem::take(&mut bar.wanted));
                // While the screen is locked, nobody can have asked for that.
                for index in wanted
                    .into_iter()
                    .flatten()
                    .filter(|_| state.lock.is_none())
                {
                    state.shell.show_workspace(index);
                    state.focused_layer = None;
                    state.needs_redraw = true;
                }
            }
            Asked::Stop => {
                state.bars.retain(|bar| bar.manager != *manager);
                manager.finished();
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, manager: &ExtWorkspaceManagerV1, _data: &()) {
        state.bars.retain(|bar| bar.manager != *manager);
    }
}

/// There is nothing to ask of a group: workspaces cannot be created.
impl Dispatch<ExtWorkspaceGroupHandleV1, ()> for Aura {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _group: &ExtWorkspaceGroupHandleV1,
        _request: ext_workspace_group_handle_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ExtWorkspaceHandleV1, WorkspaceData> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        _workspace: &ExtWorkspaceHandleV1,
        request: ext_workspace_handle_v1::Request,
        data: &WorkspaceData,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let bar = (state.bars.iter_mut()).find(|bar| bar.manager == data.manager);
        if let (ext_workspace_handle_v1::Request::Activate, Some(bar)) = (request, bar) {
            bar.wanted.retain(|index| *index != data.index);
            bar.wanted.push(data.index);
        }
    }
}
