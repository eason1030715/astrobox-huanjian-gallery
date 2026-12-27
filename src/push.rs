use astrobox_ng_wit::astrobox::psys_host_v4::{device, interconnect, register, thirdpartyapp};
use image::ImageEncoder;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::sync::Mutex;

pub const PKG_NAME: &str = "com.givemefive.pics";
const PAGE_PATH: &str = "/pages/push";
const CHUNK_SIZE: usize = 10240;
const MAIN_MAX: u32 = 400;
const PREVIEW_SIZE: u32 = 80;

#[derive(Serialize)]
struct StartMsg<'a> {
    c: &'a str,
    d: &'a str,
    f: &'a str,
    n: usize,
}

#[derive(Serialize)]
struct EndMsg<'a> {
    c: &'a str,
}

#[derive(Deserialize, Default, Debug)]
struct WatchMsg {
    c: Option<String>,
    n: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Main,
    Preview,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum SubStage {
    WaitingReady,
    Sending(usize),
}

/// What we need to remember about the thirdparty app so we can re-launch it
/// before each phase (the watch-side companion app re-launches the wear app
/// for both the main image and the preview, so we do too).
#[derive(Clone)]
struct StoredApp {
    package_name: String,
    fingerprint: Vec<u32>,
    version_code: u32,
    can_remove: bool,
    app_name: String,
}

impl From<thirdpartyapp::AppInfo> for StoredApp {
    fn from(a: thirdpartyapp::AppInfo) -> Self {
        StoredApp {
            package_name: a.package_name,
            fingerprint: a.fingerprint,
            version_code: a.version_code,
            can_remove: a.can_remove,
            app_name: a.app_name,
        }
    }
}

impl StoredApp {
    fn to_app_info(&self) -> thirdpartyapp::AppInfo {
        thirdpartyapp::AppInfo {
            package_name: self.package_name.clone(),
            fingerprint: self.fingerprint.clone(),
            version_code: self.version_code,
            can_remove: self.can_remove,
            app_name: self.app_name.clone(),
        }
    }
}

struct ConnInfo {
    addr: String,
    app: StoredApp,
}

struct PushJob {
    addr: String,
    filename: String,
    main_hex: String,
    main_total: usize,
    prev_hex: String,
    prev_total: usize,
    phase: Phase,
    stage: SubStage,
}

static CONN: Mutex<Option<ConnInfo>> = Mutex::new(None);
static JOB: Mutex<Option<PushJob>> = Mutex::new(None);

impl PushJob {
    fn current_hex(&self) -> &str {
        match self.phase {
            Phase::Main => &self.main_hex,
            Phase::Preview => &self.prev_hex,
        }
    }

    fn current_total(&self) -> usize {
        match self.phase {
            Phase::Main => self.main_total,
            Phase::Preview => self.prev_total,
        }
    }

    fn current_aim_path(&self) -> String {
        match self.phase {
            Phase::Main => "internal://mass/".to_string(),
            Phase::Preview => "internal://mass/prew/".to_string(),
        }
    }

    fn phase_label(&self) -> &'static str {
        match self.phase {
            Phase::Main => "主圖",
            Phase::Preview => "預覽圖",
        }
    }
}

pub fn is_busy() -> bool {
    JOB.lock().unwrap_or_else(|p| p.into_inner()).is_some()
}

pub fn is_connected() -> bool {
    CONN.lock().unwrap_or_else(|p| p.into_inner()).is_some()
}

/// Step 1: find the connected band, find the "環間圖庫" quick app on it,
/// subscribe to its interconnect messages, and launch its push page so the
/// watch shows its own "等待選擇" screen. No image is sent yet.
pub async fn connect() -> Result<(), String> {
    let devices = device::get_connected_device_list().await;
    let addr = devices
        .into_iter()
        .next()
        .map(|d| d.addr)
        .ok_or_else(|| "未偵測到已連接的手環".to_string())?;
    tracing::info!("connect: using device addr={addr}");

    let apps = thirdpartyapp::get_thirdparty_app_list(addr.clone())
        .await
        .map_err(|e| format!("查詢手環端應用清單失敗：{e}"))?;
    tracing::info!("thirdparty app list: {} apps", apps.len());
    let app: StoredApp = apps
        .into_iter()
        .find(|a| a.package_name == PKG_NAME)
        .ok_or_else(|| "手錶端尚未安裝「環間圖庫」快應用，請先手動安裝".to_string())?
        .into();

    register::register_interconnect_recv(addr.clone(), PKG_NAME.to_string())
        .await
        .map_err(|e| format!("訂閱手環訊息失敗：{e}"))?;

    thirdpartyapp::launch_qa(addr.clone(), app.to_app_info(), PAGE_PATH.to_string())
        .await
        .map_err(|e| format!("喚起手環端頁面失敗：{e}"))?;

    *CONN.lock().unwrap() = Some(ConnInfo { addr, app });
    Ok(())
}

async fn relaunch_qa() -> Result<String, String> {
    let (addr, app) = {
        let guard = CONN.lock().unwrap();
        let conn = guard.as_ref().ok_or("請先按「連接手環」")?;
        (conn.addr.clone(), conn.app.clone())
    };
    thirdpartyapp::launch_qa(addr.clone(), app.to_app_info(), PAGE_PATH.to_string())
        .await
        .map_err(|e| format!("喚起手環端頁面失敗：{e}"))?;
    Ok(addr)
}

/// Step 2: encode + send the picked image. Requires `connect()` to have
/// succeeded first. `compress` controls only the main image: when false the
/// original resolution is kept (re-encoded as PNG, but not downscaled); the
/// preview thumbnail is always shrunk to PREVIEW_SIZE regardless.
pub async fn send_image(image_bytes: Vec<u8>, display_name: &str, compress: bool) -> Result<(), String> {
    if is_busy() {
        return Err("正在傳送中，請稍候".to_string());
    }
    if !is_connected() {
        return Err("請先按「連接手環」".to_string());
    }

    let (main_hex, prev_hex) =
        encode_images(&image_bytes, compress).map_err(|e| format!("圖片處理失敗：{e}"))?;
    let filename = sanitize_filename(display_name);

    let main_total = chunk_count(main_hex.len());
    let prev_total = chunk_count(prev_hex.len());
    tracing::info!(
        "encoded images: main {}B/{} chunks, preview {}B/{} chunks",
        main_hex.len() / 2,
        main_total,
        prev_hex.len() / 2,
        prev_total
    );

    let addr = relaunch_qa().await?;

    {
        let mut guard = JOB.lock().unwrap();
        *guard = Some(PushJob {
            addr: addr.clone(),
            filename,
            main_hex,
            main_total,
            prev_hex,
            prev_total,
            phase: Phase::Main,
            stage: SubStage::WaitingReady,
        });
    }

    send_start_for_current_phase(&addr).await
}

async fn send_start_for_current_phase(addr: &str) -> Result<(), String> {
    let (aim_path, filename, total) = {
        let guard = JOB.lock().unwrap();
        let job = guard.as_ref().ok_or("內部狀態遺失")?;
        (
            job.current_aim_path(),
            format!("{}.png", job.filename),
            job.current_total(),
        )
    };
    send_start(addr, &aim_path, &filename, total).await
}

async fn send_start(addr: &str, aim_path: &str, filename: &str, total: usize) -> Result<(), String> {
    let msg = StartMsg {
        c: "start",
        d: aim_path,
        f: filename,
        n: total,
    };
    let json = serde_json::to_string(&msg).map_err(|e| e.to_string())?;
    tracing::info!("-> send start: {json}");
    interconnect::send_qaic_message(addr.to_string(), PKG_NAME.to_string(), json)
        .await
        .map_err(|e| format!("送出 start 訊息失敗：{e}"))
}

fn encode_chunk_wire(index: usize, hex_chunk: &str) -> String {
    format!("d{:08}{}", index, hex_chunk)
}

async fn send_chunk(addr: &str, hex: &str, index: usize) -> Result<(), String> {
    let start = index * CHUNK_SIZE;
    let end = ((index + 1) * CHUNK_SIZE).min(hex.len());
    let chunk = &hex[start..end];
    let wire = encode_chunk_wire(index, chunk);
    interconnect::send_qaic_message(addr.to_string(), PKG_NAME.to_string(), wire)
        .await
        .map_err(|e| format!("傳送第 {index} 片失敗：{e}"))
}

async fn send_end(addr: &str) -> Result<(), String> {
    let json = serde_json::to_string(&EndMsg { c: "end" }).map_err(|e| e.to_string())?;
    tracing::info!("-> send end: {json}");
    interconnect::send_qaic_message(addr.to_string(), PKG_NAME.to_string(), json)
        .await
        .map_err(|e| format!("送出 end 訊息失敗：{e}"))
}

fn chunk_count(len: usize) -> usize {
    if len == 0 {
        1
    } else {
        (len + CHUNK_SIZE - 1) / CHUNK_SIZE
    }
}

fn parse_watch_msg(raw: &str) -> Option<WatchMsg> {
    if let Ok(msg) = serde_json::from_str::<WatchMsg>(raw) {
        if msg.c.is_some() {
            return Some(msg);
        }
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) {
        for key in ["payloadText", "data", "message", "payload", "msg", "d"] {
            if let Some(inner) = v.get(key).and_then(|x| x.as_str()) {
                if let Ok(msg) = serde_json::from_str::<WatchMsg>(inner) {
                    if msg.c.is_some() {
                        return Some(msg);
                    }
                }
                // The watch's compact chunk-ack wire format ("d" + 8-digit
                // index) is not JSON; parse it directly when nested in the
                // envelope too.
                if let Some(parsed) = parse_compact_ack(inner) {
                    return Some(parsed);
                }
            }
        }
    }
    parse_compact_ack(raw)
}

/// The watch may ack a chunk using the same compact non-JSON format the
/// phone app sends chunks in ("d" + 8-digit zero-padded index), rather than
/// JSON {"c":"d","n":i}. Handle both.
fn parse_compact_ack(s: &str) -> Option<WatchMsg> {
    let rest = s.strip_prefix('d')?;
    if rest.len() < 8 {
        return None;
    }
    let (digits, _) = rest.split_at(8);
    let n: usize = digits.parse().ok()?;
    Some(WatchMsg {
        c: Some("d".to_string()),
        n: Some(n),
    })
}

enum Decision {
    SendFirstChunk { addr: String, hex: String },
    SendChunk { addr: String, hex: String, index: usize, total: usize },
    FinishPhase { addr: String },
    Ignore,
}

pub async fn handle_interconnect_message(raw_payload: &str) {
    tracing::info!("<- interconnect-message raw: {raw_payload}");
    let Some(msg) = parse_watch_msg(raw_payload) else {
        tracing::warn!("interconnect-message: could not parse payload as a watch message");
        return;
    };
    tracing::info!("<- interconnect-message parsed: {msg:?}");

    let decision = match msg.c.as_deref().unwrap_or("") {
        "ready" => {
            let mut guard = JOB.lock().unwrap();
            match guard.as_mut() {
                Some(job) if job.stage == SubStage::WaitingReady => Decision::SendFirstChunk {
                    addr: job.addr.clone(),
                    hex: job.current_hex().to_string(),
                },
                _ => Decision::Ignore,
            }
        }
        "d" => {
            let ack_index = msg.n.unwrap_or(usize::MAX);
            let mut guard = JOB.lock().unwrap();
            match guard.as_mut() {
                Some(job) => match job.stage {
                    SubStage::Sending(expected) if expected == ack_index => {
                        let next = expected + 1;
                        let total = job.current_total();
                        let addr = job.addr.clone();
                        if next < total {
                            job.stage = SubStage::Sending(next);
                            Decision::SendChunk {
                                addr,
                                hex: job.current_hex().to_string(),
                                index: next,
                                total,
                            }
                        } else {
                            Decision::FinishPhase { addr }
                        }
                    }
                    _ => {
                        tracing::warn!("unexpected ack n={ack_index}, stage={:?}", job.stage);
                        Decision::Ignore
                    }
                },
                None => Decision::Ignore,
            }
        }
        other => {
            tracing::warn!("unhandled watch message c={other}");
            Decision::Ignore
        }
    };

    match decision {
        Decision::Ignore => {}
        Decision::SendFirstChunk { addr, hex } => {
            if let Err(e) = send_chunk(&addr, &hex, 0).await {
                fail_job(&e).await;
                return;
            }
            {
                let mut guard = JOB.lock().unwrap();
                if let Some(job) = guard.as_mut() {
                    job.stage = SubStage::Sending(0);
                }
            }
            report_progress(1).await;
        }
        Decision::SendChunk { addr, hex, index, total } => {
            if let Err(e) = send_chunk(&addr, &hex, index).await {
                fail_job(&e).await;
                return;
            }
            let pct = ((index + 1) as f64 / total as f64 * 100.0).round() as u32;
            report_progress(pct).await;
        }
        Decision::FinishPhase { addr } => {
            if let Err(e) = send_end(&addr).await {
                fail_job(&e).await;
                return;
            }
            advance_phase(&addr).await;
        }
    }
}

async fn report_progress(pct: u32) {
    let label = {
        let guard = JOB.lock().unwrap();
        match guard.as_ref() {
            Some(job) => job.phase_label(),
            None => return,
        }
    };
    crate::ui::set_sync_status(format!("{label}傳送中 {pct}%"), String::new());
}

async fn advance_phase(addr: &str) {
    let next_phase = {
        let mut guard = JOB.lock().unwrap();
        match guard.as_mut() {
            Some(job) if job.phase == Phase::Main => {
                job.phase = Phase::Preview;
                job.stage = SubStage::WaitingReady;
                Some(Phase::Preview)
            }
            Some(_) => None,
            None => return,
        }
    };

    match next_phase {
        Some(Phase::Preview) => {
            crate::ui::set_sync_status("主圖已完成，準備傳送預覽圖...".to_string(), String::new());
            let relaunched = relaunch_qa().await;
            if let Err(e) = relaunched {
                fail_job(&e).await;
                return;
            }
            if let Err(e) = send_start_for_current_phase(addr).await {
                fail_job(&e).await;
            }
        }
        _ => {
            {
                let mut guard = JOB.lock().unwrap();
                *guard = None;
            }
            crate::ui::on_item_done(true, "手環端環間圖庫應已收到新圖片。".to_string()).await;
        }
    }
}

async fn fail_job(reason: &str) {
    tracing::warn!("push job failed: {reason}");
    {
        let mut guard = JOB.lock().unwrap();
        *guard = None;
    }
    crate::ui::on_item_done(false, reason.to_string()).await;
}

fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = match base.rfind('.') {
        Some(pos) if pos > 0 => &base[..pos],
        _ => base,
    };
    // Replace runs of anything other than alnum/_/- with a single "_" so
    // e.g. "a.b.c" stays readable as "a_b_c" instead of being squished into
    // "abc".
    let mut cleaned = String::with_capacity(stem.len());
    let mut last_was_sep = false;
    for c in stem.chars() {
        if c.is_alphanumeric() || c == '_' || c == '-' {
            cleaned.push(c);
            last_was_sep = false;
        } else if !last_was_sep {
            cleaned.push('_');
            last_was_sep = true;
        }
    }
    let cleaned = cleaned.trim_matches('_');
    const MAX_LEN: usize = 48;
    let truncated: String = cleaned.chars().take(MAX_LEN).collect();
    if truncated.is_empty() {
        "image".to_string()
    } else {
        truncated
    }
}

/// When `compress` is true, resizes to fit within MAIN_MAX x MAIN_MAX;
/// otherwise keeps the original resolution. Always crops a
/// PREVIEW_SIZE x PREVIEW_SIZE thumbnail regardless. Both are re-encoded as
/// RGB8 (no alpha) PNG at max compression to keep the watch's limited
/// storage usage down.
fn encode_images(bytes: &[u8], compress: bool) -> Result<(String, String), String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;

    let main_img = if compress && (img.width() > MAIN_MAX || img.height() > MAIN_MAX) {
        img.resize(MAIN_MAX, MAIN_MAX, image::imageops::FilterType::Lanczos3)
    } else {
        img.clone()
    };
    let main_hex = encode_png_hex(&main_img)?;

    let prev_img = make_thumbnail(&img, PREVIEW_SIZE);
    let prev_hex = encode_png_hex(&prev_img)?;

    Ok((main_hex, prev_hex))
}

fn make_thumbnail(img: &image::DynamicImage, size: u32) -> image::DynamicImage {
    let (w, h) = (img.width(), img.height());
    if w <= size && h <= size {
        return img.clone();
    }
    let scale = (size as f64 / w as f64).max(size as f64 / h as f64);
    let new_w = ((w as f64 * scale).round() as u32).max(size);
    let new_h = ((h as f64 * scale).round() as u32).max(size);
    let scaled = img.resize_exact(new_w, new_h, image::imageops::FilterType::Lanczos3);
    let x = (new_w - size) / 2;
    let y = (new_h - size) / 2;
    scaled.crop_imm(x, y, size, size)
}

fn encode_png_hex(img: &image::DynamicImage) -> Result<String, String> {
    use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};

    let rgb = img.to_rgb8();
    let mut buf = Vec::new();
    let encoder = PngEncoder::new_with_quality(&mut buf, CompressionType::Best, PngFilterType::Adaptive);
    encoder
        .write_image(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(bytes_to_hex(&buf))
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{:02x}", b);
    }
    s
}
