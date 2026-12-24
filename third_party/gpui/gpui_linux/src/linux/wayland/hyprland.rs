use std::sync::atomic::{AtomicU32, Ordering};
use std::{io::Write as _, os::unix::net::UnixStream, path::Path, sync::Arc, time::Duration};

use gpui::{BackgroundExecutor, Pixels, Size, Task, px, size};
use smol::io::AsyncReadExt as _;
use wayland_client::{QueueHandle, globals::GlobalList};
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;
use wayland_protocols::xdg::toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1;

use super::WaylandClientStatePtr;

const SETTLE: Duration = Duration::from_millis(50);
const TIMEOUT: Duration = Duration::from_millis(250);
const MAX_REPLY_BYTES: u64 = 1024 * 1024;
static NEXT_TAG: AtomicU32 = AtomicU32::new(1);

wayland_client::delegate_noop!(WaylandClientStatePtr: ignore XdgToplevelTagManagerV1);

#[derive(Clone)]
pub(crate) struct Hyprland {
    tags: XdgToplevelTagManagerV1,
    socket: Arc<Path>,
    executor: BackgroundExecutor,
}

impl Hyprland {
    pub(crate) fn bind(
        globals: &GlobalList,
        qh: &QueueHandle<WaylandClientStatePtr>,
        executor: BackgroundExecutor,
    ) -> Option<Self> {
        let socket = Path::new(&std::env::var_os("XDG_RUNTIME_DIR")?)
            .join("hypr")
            .join(std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?)
            .join(".socket.sock");
        socket.exists().then_some(())?;
        Some(Self {
            tags: globals.bind(qh, 1..=1, ()).ok()?,
            socket: socket.into(),
            executor,
        })
    }

    pub(crate) fn tag(&self, toplevel: &XdgToplevel) -> String {
        let tag = format!("window-{}", NEXT_TAG.fetch_add(1, Ordering::Relaxed));
        self.tags.set_toplevel_tag(toplevel, tag.clone());
        tag
    }

    pub(crate) fn placement(&self, tag: String) -> Task<Option<Placement>> {
        let (socket, executor) = (self.socket.clone(), self.executor.clone());
        self.executor.spawn(async move {
            executor.timer(SETTLE).await;
            let timeout = async {
                executor.timer(TIMEOUT).await;
                None
            };
            let reply = smol::future::or(clients(&socket), timeout).await?;
            placement_in(&reply, &tag, std::process::id())
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Placement {
    Floating(Size<Pixels>),
    Tiled,
    Maximized,
}

async fn clients(socket: &Path) -> Option<Vec<u8>> {
    let mut stream = UnixStream::connect(socket).ok()?;
    stream.write_all(b"j/clients").ok()?;
    let mut reply = Vec::new();
    let mut stream = smol::Async::new(stream).ok()?.take(MAX_REPLY_BYTES);
    stream.read_to_end(&mut reply).await.ok()?;
    Some(reply)
}

fn placement_in(reply: &[u8], tag: &str, pid: u32) -> Option<Placement> {
    let clients: Vec<serde_json::Value> =
        serde_json::from_str(&String::from_utf8_lossy(reply)).ok()?;
    let client = clients
        .iter()
        .find(|client| client["xdgTag"] == tag && client["pid"] == pid)?;
    let side = |axis: usize| {
        let length = client["size"][axis].as_f64().filter(|side| *side > 0.)?;
        Some(px(length as f32))
    };
    let floating = client["floating"].as_bool()?;
    match client["fullscreen"].as_i64()? {
        0 if floating => Some(Placement::Floating(size(side(0)?, side(1)?))),
        0 => Some(Placement::Tiled),
        1 => Some(Placement::Maximized),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(pid: u32, tag: &str, floating: bool, fullscreen: u8, size: [u32; 2]) -> String {
        format!(
            r#"{{"address":"0x1","mapped":true,"size":{size:?},"floating":{floating},"pid":{pid},"title":"a","fullscreen":{fullscreen},"xdgTag":"{tag}"}}"#
        )
    }

    #[test]
    fn a_reply_places_only_the_window_with_this_tag_and_process() {
        let floating = Some(Placement::Floating(size(px(960.), px(630.))));
        for (is_floating, fullscreen, expected) in [
            (true, 0, floating),
            (false, 0, Some(Placement::Tiled)),
            (true, 1, Some(Placement::Maximized)),
            (false, 1, Some(Placement::Maximized)),
            (true, 2, None),
        ] {
            let reply = format!(
                "[{},{},{}]",
                client(8, "window-1", false, 0, [1, 1]),
                client(7, "window-2", !is_floating, 0, [2, 2]),
                client(7, "window-1", is_floating, fullscreen, [960, 630]),
            );
            assert_eq!(placement_in(reply.as_bytes(), "window-1", 7), expected);
            assert_eq!(placement_in(reply.as_bytes(), "window-3", 7), None);
            assert_eq!(placement_in(reply.as_bytes(), "window-1", 9), None);
            assert_eq!(
                placement_in(&reply.as_bytes()[..reply.len() - 1], "window-1", 7),
                None
            );
        }
    }

    #[test]
    fn a_title_that_is_not_utf8_does_not_hide_the_window() {
        let mut reply = format!("[{}]", client(7, "window-1", false, 0, [1, 1])).into_bytes();
        let title = reply
            .windows(3)
            .position(|bytes| bytes == b"\"a\"")
            .unwrap();
        reply[title + 1] = 0xff;
        assert_eq!(placement_in(&reply, "window-1", 7), Some(Placement::Tiled));
    }
}
