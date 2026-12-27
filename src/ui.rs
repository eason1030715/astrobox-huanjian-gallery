use astrobox_ng_wit::astrobox::psys_host_v4::{
    dialog,
    dialog::{FilterConfig, PickConfig},
    ui,
};
use std::sync::Mutex;

const EVT_CONNECT: &str = "connect";
const EVT_PICK: &str = "pick";
const EVT_SEND: &str = "send";
const EVT_CLEAR: &str = "clear";
const EVT_TOGGLE_COMPRESS: &str = "toggle_compress";

struct QueueItem {
    name: String,
    data: Vec<u8>,
}

struct AppState {
    root_element_id: Option<String>,
    connected: bool,
    queue: Vec<QueueItem>,
    compress: bool,
    processing: bool,
    queue_total: usize,
    queue_sent: usize,
    status: String,
    detail: String,
}

impl Default for AppState {
    fn default() -> Self {
        AppState {
            root_element_id: None,
            connected: false,
            queue: Vec::new(),
            compress: true,
            processing: false,
            queue_total: 0,
            queue_sent: 0,
            status: "尚未連接，請先按「連接手環」。".to_string(),
            detail: "連接後手環會開啟環間圖庫並等待選擇。".to_string(),
        }
    }
}

static APP_STATE: Mutex<Option<AppState>> = Mutex::new(None);

fn with_state<R>(f: impl FnOnce(&mut AppState) -> R) -> R {
    let mut guard = APP_STATE.lock().unwrap_or_else(|p| p.into_inner());
    if guard.is_none() {
        *guard = Some(AppState::default());
    }
    f(guard.as_mut().unwrap())
}

pub async fn handle_ui_event(_event: ui::Event, event_id: &str, _event_payload: &str) {
    match event_id {
        EVT_CONNECT => do_connect().await,
        EVT_PICK => pick_image().await,
        EVT_SEND => start_queue().await,
        EVT_CLEAR => clear_selection(),
        EVT_TOGGLE_COMPRESS => toggle_compress(),
        _ => {}
    }
}

pub fn render_main_ui(element_id: &str) {
    with_state(|state| {
        state.root_element_id = Some(element_id.to_string());
    });
    render_saved();
}

const COLOR_BG_PANEL: &str = "#1b1f24";
const COLOR_BORDER: &str = "#30363d";
const COLOR_BLUE: &str = "#1976d2";
const COLOR_GREEN: &str = "#2e7d32";
const COLOR_RED: &str = "#702a2a";
const COLOR_GRAY: &str = "#3a3f46";
const COLOR_DIM: &str = "#9aa0a6";

fn panel() -> ui::Element {
    ui::Element::new(ui::ElementType::Div, None)
        .flex()
        .flex_direction(ui::FlexDirection::Column)
        .width_full()
        .bg(COLOR_BG_PANEL)
        .border(1, COLOR_BORDER)
        .radius(12)
        .padding(14)
        .gap(6)
}

fn action_button(label: &str, color: &str, event_id: &str) -> ui::Element {
    ui::Element::new(ui::ElementType::Button, Some(label))
        .bg(color)
        .text_color("#ffffff")
        .radius(8)
        .padding(10)
        .on(ui::Event::Click, event_id)
}

fn build_main_ui() -> ui::Element {
    let (connected, compress, processing, queue_len, queue_total, queue_sent, status, detail, queue_preview) =
        with_state(|state| {
            let preview = queue_preview_text(&state.queue);
            (
                state.connected,
                state.compress,
                state.processing,
                state.queue.len(),
                state.queue_total,
                state.queue_sent,
                state.status.clone(),
                state.detail.clone(),
                preview,
            )
        });

    let connect_label = if connected { "已連接（重新連接）" } else { "連接手環" };
    let connect_color = if connected { COLOR_GREEN } else { COLOR_BLUE };
    let compress_label = if compress { "原圖品質：壓縮 (≤400px)" } else { "原圖品質：原始大小" };
    let send_label = if processing {
        format!("傳送中... ({queue_sent}/{queue_total})")
    } else {
        format!("送出到手環 ({queue_len} 張待傳)")
    };
    let send_color = if processing { COLOR_GRAY } else { COLOR_GREEN };

    let status_panel = panel()
        .child(ui::Element::new(ui::ElementType::P, Some(status.as_str())).size(18))
        .child(ui::Element::new(ui::ElementType::P, Some(detail.as_str())).size(14).text_color(COLOR_DIM));

    let queue_panel = panel()
        .child(ui::Element::new(ui::ElementType::P, Some(queue_preview.as_str())).size(14).text_color(COLOR_DIM));

    let options_row = ui::Element::new(ui::ElementType::Div, None)
        .flex()
        .flex_direction(ui::FlexDirection::Row)
        .gap(10)
        .child(action_button(compress_label, COLOR_GRAY, EVT_TOGGLE_COMPRESS))
        .child(action_button(connect_label, connect_color, EVT_CONNECT));

    let action_row = ui::Element::new(ui::ElementType::Div, None)
        .flex()
        .flex_direction(ui::FlexDirection::Row)
        .gap(10)
        .child(action_button("選擇圖片", COLOR_BLUE, EVT_PICK))
        .child(action_button(&send_label, send_color, EVT_SEND))
        .child(action_button("清除選擇", COLOR_RED, EVT_CLEAR));

    ui::Element::new(ui::ElementType::Div, None)
        .flex()
        .flex_direction(ui::FlexDirection::Column)
        .width_full()
        .align_center()
        .padding(16)
        .gap(12)
        .child(ui::Element::new(ui::ElementType::P, Some("環間圖庫 V3 同步器")).size(26))
        .child(status_panel)
        .child(queue_panel)
        .child(options_row)
        .child(action_row)
}

fn queue_preview_text(queue: &[QueueItem]) -> String {
    if queue.is_empty() {
        return "佇列是空的，按「選擇圖片」可以一次加一張、連續加入多張。".to_string();
    }
    const MAX_SHOWN: usize = 5;
    let shown: Vec<&str> = queue.iter().take(MAX_SHOWN).map(|q| q.name.as_str()).collect();
    let mut text = format!("佇列 ({})：{}", queue.len(), shown.join("、"));
    if queue.len() > MAX_SHOWN {
        text.push_str(&format!(" ...等 {} 張", queue.len() - MAX_SHOWN));
    }
    text
}

fn render_saved() {
    let root = with_state(|state| state.root_element_id.clone());
    if let Some(root_element_id) = root {
        ui::render(&root_element_id, build_main_ui());
    }
}

/// Called from push.rs to report mid-transfer progress for the current item.
pub fn set_sync_status(status: String, detail: String) {
    with_state(|state| {
        state.status = status;
        if !detail.is_empty() {
            state.detail = detail;
        }
    });
    render_saved();
}

/// Called from push.rs when the current queue item finishes (success or
/// failure). On success, advances to the next queued item automatically; on
/// failure, stops the queue so the user can inspect and retry.
pub async fn on_item_done(success: bool, message: String) {
    if !success {
        with_state(|state| {
            state.processing = false;
            state.status = format!("傳送失敗：{message}");
            state.detail = "佇列已暫停，剩餘項目仍在佇列中，可按「送出到手環」繼續。".to_string();
        });
        render_saved();
        return;
    }

    with_state(|state| state.queue_sent += 1);

    let next_item = with_state(|state| {
        if state.queue.is_empty() {
            None
        } else {
            Some(state.queue.remove(0))
        }
    });

    match next_item {
        Some(item) => {
            let (sent, total) = with_state(|state| (state.queue_sent, state.queue_total));
            with_state(|state| {
                state.status = format!("第 {sent}/{total} 張已完成，準備傳送下一張...");
                state.detail.clear();
            });
            render_saved();
            send_one(item.name, item.data).await;
        }
        None => {
            let total = with_state(|state| state.queue_total);
            with_state(|state| {
                state.processing = false;
                state.status = format!("全部 {total} 張已推送完成！");
                state.detail = message;
                state.queue_total = 0;
                state.queue_sent = 0;
            });
            render_saved();
        }
    }
}

async fn send_one(name: String, data: Vec<u8>) {
    let compress = with_state(|state| state.compress);
    with_state(|state| {
        state.status = format!("正在傳送：{name}");
        state.detail.clear();
    });
    render_saved();

    if let Err(e) = crate::push::send_image(data, &name, compress).await {
        with_state(|state| {
            state.processing = false;
            state.status = format!("傳送失敗：{e}");
            state.detail = "剩餘項目仍在佇列中，可按「送出到手環」繼續。".to_string();
        });
        render_saved();
    }
}

async fn start_queue() {
    let (connected, queue_len, already_processing) =
        with_state(|state| (state.connected, state.queue.len(), state.processing));

    if !connected {
        with_state(|state| state.status = "請先按「連接手環」".to_string());
        render_saved();
        return;
    }
    if queue_len == 0 {
        with_state(|state| state.status = "請先選擇至少一張圖片。".to_string());
        render_saved();
        return;
    }
    if already_processing || crate::push::is_busy() {
        with_state(|state| state.status = "正在傳送中，請稍候。".to_string());
        render_saved();
        return;
    }

    with_state(|state| {
        state.processing = true;
        state.queue_total = state.queue.len();
        state.queue_sent = 0;
    });

    let first = with_state(|state| state.queue.remove(0));
    render_saved();
    send_one(first.name, first.data).await;
}

async fn do_connect() {
    with_state(|state| state.status = "正在連接手環、開啟環間圖庫...".to_string());
    render_saved();

    match crate::push::connect().await {
        Ok(()) => {
            with_state(|state| {
                state.connected = true;
                state.status = "已連接，手環應已開啟環間圖庫。可以選擇圖片。".to_string();
                state.detail.clear();
            });
        }
        Err(e) => {
            with_state(|state| {
                state.connected = false;
                state.status = format!("連接失敗：{e}");
            });
        }
    }
    render_saved();
}

async fn pick_image() {
    with_state(|state| state.status = "正在開啟選圖視窗...".to_string());
    render_saved();

    let picked = dialog::pick_file(
        PickConfig {
            read: true,
            copy_to: None,
        },
        FilterConfig {
            multiple: false,
            extensions: vec!["png".into(), "jpg".into(), "jpeg".into()],
            default_directory: String::new(),
            default_file_name: String::new(),
        },
    )
    .await;

    let picked = match picked {
        Ok(p) => p,
        Err(e) => {
            with_state(|state| state.status = format!("選圖失敗：{e}"));
            render_saved();
            return;
        }
    };

    if picked.data.is_empty() {
        with_state(|state| state.status = "未選擇圖片。".to_string());
        render_saved();
        return;
    }

    with_state(|state| {
        state.queue.push(QueueItem {
            name: safe_image_name(&picked.name),
            data: picked.data,
        });
        state.status = format!("已加入佇列，共 {} 張。可以繼續選圖或按「送出到手環」。", state.queue.len());
        state.detail.clear();
    });
    render_saved();
}

fn clear_selection() {
    with_state(|state| {
        state.queue.clear();
        state.status = "已清除佇列。".to_string();
        state.detail.clear();
        if !state.processing {
            state.queue_total = 0;
            state.queue_sent = 0;
        }
    });
    render_saved();
}

fn toggle_compress() {
    with_state(|state| state.compress = !state.compress);
    render_saved();
}

fn safe_image_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "image.png".to_string();
    }
    if [".png", ".jpg", ".jpeg", ".PNG", ".JPG", ".JPEG"]
        .iter()
        .any(|suffix| trimmed.ends_with(suffix))
    {
        trimmed.to_string()
    } else {
        format!("{}.png", trimmed)
    }
}
