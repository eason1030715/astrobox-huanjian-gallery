# 環間圖庫 V3 — 環間圖庫國際版同步器

AstroBox NG 外掛,讓小米手環（Xiaomi Smart Band，國際版）可以透過「環間圖庫」快應用（`com.givemefive.pics`，原作者 NEORUAA / GiveMeFive）同步手機上的照片到手環相簿。

## 為什麼需要這個

官方做法是用獨立的 Android APK（`com.givemefive.pics`）透過小米穿戴 SDK（`XMS_WEARABLE_SERVICE`，綁定 `com.mi.health`）偵測已連接的手環節點，再呼叫快應用、傳送圖片。但在國際版 Mi Fitness 上，這個服務回報的已連接裝置清單是空的 —— 即使 Mi Fitness 自己顯示「已連接」、即使關掉所有背景程式、重開機,APK 依然抓不到設備,完全卡在「獲取已連接設備失敗」。

這個根本原因出在官方 App 本身，外部修不了。但使用者同時裝了一批功能正常的 AstroBox 插件（如 HyperBox 同步器、BandBox 輔助等）—— 它們完全不經過 Mi Fitness 的服務，而是直接用 **AstroBox 自己的 BLE / interconnect 通道**。所以解法是：繞過官方 APK，改寫一個 AstroBox 插件，直接用 AstroBox 自己已經能正常運作的連線管道，重現原本 APK 與手環端快應用之間的傳輸協定。

## 之前失敗過一次

早先確實有人（另一個 AI 協助）寫過一版 AstroBox 插件，但在 AstroBox 2.0.2 上會直接崩潰，錯誤是 `Plugin thread dropped the response`。當時的「修復」只是把手錶端傳送功能整個拿掉，讓插件至少能載入不崩潰，但完全沒有同步功能。

### 根因

AstroBox 插件系統的 API Level 2/3（`astrobox-ng-wit` 0.2.x/0.3.x）要求插件手動把 host 回傳的 `future` 橋接出去（`wit_future::new()` + `spawn()` + `writer.write()`）。AstroBox 自己的 WIT 介面原始碼註解明確點名過這個模式是已知的錯誤來源：guest 端 spawn 出去的任務如果沒人 drain，host 那邊等待的 future 就永遠不會完成 —— 症狀正好對得上 `Plugin thread dropped the response`。

### 修法

全部重寫，改用 **API Level 4**（`astrobox-ng-wit` 0.4.0）。Level 4 底下，所有 host 函式與插件匯出的介面都是直接的 `async fn`，回傳值直接就是 `Result<T, String>`，完全不需要手動橋接 future，連帶把這整類錯誤一起消除。Level 4 仍然保留原生 UI builder（Level 5 之後改成純網頁式 UI，沒有原生元件），所以不需要為了修 bug 犧牲介面。

## 協定怎麼來的

透過 `jadx` 反編譯原始 Android APK（`com.givemefive.pics`），逐行還原出完整的傳輸協定：

- 握手訊息：`{"c":"start","d":aimPath,"f":filename,"n":分片數}` → 等待 `{"c":"ready"}` → 逐片傳送 → 收到對應 `{"c":"d","n":i}` ack 才送下一片 → 全部送完送 `{"c":"end"}`。
- 分片用的是緊湊格式（不是 JSON）：`"d" + 8 位數補零的分片序號 + 16 進位資料`，每片上限 10240 字元。
- 主圖目的路徑是 `internal://mass/`、預覽縮圖是 `internal://mass/prew/`，一次推送會依序做兩輪（主圖、預覽圖各自重新 `launch_qa` + 握手）。
- 圖片重新編碼成 RGB8（去掉透明通道）PNG、最高壓縮等級，縮小手環端儲存佔用；預覽縮圖固定裁切置中成 80×80。

AstroBox 端用到的 host 介面：`device::get_connected_device_list`、`thirdpartyapp::get_thirdparty_app_list` / `launch_qa`、`register::register_interconnect_recv`、`interconnect::send_qaic_message`、`dialog::pick_file`。其中 `register_interconnect_recv` 需要在 manifest 的 `permissions` 裡明確列出這個確切的函式名稱字串（不是籠統的 `"register"`），不然訂閱會被 AstroBox 直接拒絕，插件會收不到手環回傳的任何訊息。

`interconnect-message` 事件的實際 payload 格式，WIT 規格裡完全沒有定義結構，是實機測試後才確認的：
```json
{"addr":"...","payloadHex":"...","payloadText":"{\"c\":\"ready\"}","pkgName":"com.givemefive.pics"}
```
手環真正的訊息包在 `payloadText` 字串裡面，需要自己再解一層 JSON。

## 功能

- **連接手環**：找已連接裝置、找「環間圖庫」快應用、訂閱訊息、喚起手錶端頁面。
- **選擇圖片**：可以連續點選多張，依序加入佇列，不會互相覆蓋。
- **原圖 / 壓縮切換**：預設壓縮到最長邊 ≤400px；也可以切換成原始解析度直接送（檔案較大，請自行注意手環儲存空間）。預覽縮圖固定都是 80×80，不受這個切換影響。
- **送出到手環**：一次把整個佇列依序送完，一張完成才送下一張；中途失敗會停下來，佇列裡剩下的項目還在，按一次「送出到手環」可以繼續。
- **清除選擇**：清空佇列。

## 已知限制 / 相容性

目前只在 **韌體 3.2.7** 的國際版 Xiaomi Smart Band 10 上實機驗證過完整的傳送流程（連接 → 選圖 → 佇列傳送 → 主圖+預覽圖都確認收到 watch 端 ack）。其他韌體版本或其他機型未測試，`interconnect-message` 的 payload 包裝格式也可能隨 AstroBox 版本而不同，如果遇到卡住，先看 AstroBox 主程式日誌裡的 `huanjian_gallery_v3::push` 這幾行，看收到的原始 payload 長什麼樣子。

## 安裝

1. `cargo build --release --target wasm32-wasip2`
2. 把 `target/wasm32-wasip2/release/huanjian_gallery_v3.wasm`、`manifest.json`、`icon.png` 一起放進 `~/Library/Application Support/moe.astralsight.astrobox/plugins/HuanjianGallery-環間圖庫-V3/`（macOS 路徑，其他平台對應各自的 AstroBox 設定目錄）。
3. 重啟 AstroBox。
