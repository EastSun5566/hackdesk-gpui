# Findings

這個 prototype 用 crates.io 的 `gpui` 0.3.0 寫成，沒有用任何 GPUI 元件庫。以下結果在 Linux 雲端容器上取得：沒有 GPU，用 Mesa lavapipe 軟體 Vulkan 繪圖，4 核心。macOS 上還沒試過。

## 兩個核心風險

### 1. 非游標行隱藏語法，游標和點擊仍對應到原始碼：可行

- `display.rs` 把每一行切成三種片段：保留、隱藏、替換（`-` 換成 `•`）。每個片段都記錄 source 和 display 的範圍，兩個方向都能換算 offset。這個機制約 100 行，邏輯是純函式，可以單獨測試。
- 已用真實的文字排版驗證（`tests/editor.rs`）：
  - 被隱藏的 `**` 兩側畫在同一個 x 位置。
  - 點在 `bold` 的 `o` 後面，游標會落在原始碼對應的 byte。
- 用 xdotool 對 Xvfb 上的真實視窗操作：點擊、打字、Enter、存檔都正常。新打的 `## New heading` 在離開該行後立即變成標題。存檔後跟原檔比對，只多了新打的內容。

### 2. 同一份文件中，不同行用不同字級：可行，而且很直接

- GPUI 的 `shape_text` 每次呼叫都能指定字級，所以每一行各自排版、往下堆疊就好。標題、內文、程式碼各有字級和行高，換行也各自計算。
- 測試確認 h1 的行高超過內文的 1.5 倍。

**結論：** CodeMirror live preview 的兩個核心機制，在原生 GPUI 上大約 1,500 行（不含測試）就能做到可用。難點不在 GPUI，而在 offset 對照表和 Markdown 範圍的計算，這部分是純 Rust 邏輯，容易測試。

## 數字

| 項目 | 結果 |
|---|---|
| 程式碼 | src 約 1,500 行（不含測試）；editor.rs 約 770 行最大 |
| 乾淨的 release build | 4 分 16 秒（4 核心），執行檔 40 MB（未 strip） |
| 改一個檔案後的 debug build | 約 12 秒 |
| `target/` 大小 | 約 8.5 GB（debug 加 release） |
| 每次按鍵（約 290 行、6 KB） | 1.7 ms |
| 每次按鍵（約 2,900 行、63 KB） | 30 ms，超過 16 ms 的一幀預算 |

每次按鍵的時間包含：重新解析整份文件，以及每一幀重新排版每一行兩次（量高度一次、畫一次）。

## 遇到的 GPUI 缺口與坑

- **中文粗體在 Linux 上不會變粗。** 系統的中文字型（文泉驛）沒有粗體字重，GPUI 也不會合成粗體。Quiet 為此自己補了 `0110-synthetic-bold.patch`。macOS 的 PingFang 有粗體，需要在 Mac 上確認。
- **`KeyBinding::new("secondary-s")` 會 panic。** 0.3.0 的 `KeyBinding::new` 不接受 `secondary-`，要自己依平台換成 `cmd-` 或 `ctrl-`。
- **crates.io 的 0.3.0 比 GitHub `main` 舊。** headless 截圖要開 `test-support` feature；`main` 上的 `headless-renderer` feature 和平台 crate 改名都還沒發布。升到下一版要照 `RELEASE_NOTES.md` 調整。
- **headless 截圖很好用。** `HeadlessAppContext` 加 `current_headless_renderer` 可以在沒有螢幕的環境畫出 PNG，適合讓 agent 自己檢查畫面，作用類似 HackDesk 的 `pnpm render:preview`。
- Quiet 的 93 個 GPUI patch，是做完一個成熟筆記 app 會遇到的問題清單。CJK 換行、IME、字型 fallback、剪貼簿 HTML，在這個 prototype 之後都可能需要處理。

## 還沒驗證、還沒做的

- **IME 實際手感**：只用測試模擬了組字到確認的流程。注音和拼音選字窗的位置（`bounds_for_range`）需要在 Mac 上實際打字確認。
- **長文件**：需要虛擬化（Quiet 用 `gpui::list` 只排版可見的行）和增量解析。
- **游標自動捲動**：打字超出畫面時不會自動捲動。
- **其他功能**：雙擊選字、拖放、深色模式、表格、圖片、數學、Mermaid、HackMD 專屬語法、協作同步都還沒做。
- **跨換行的選取畫法**是簡化版。

## 建議的下一步

1. 在 Mac 上 `cargo run`，實際打中文，看 IME 和中文粗體。
2. 改用 `gpui::list` 虛擬化，量 3,000 行以上的文件。
3. 加游標自動捲動，再加 HackMD 語法（`==mark==`、alert、圖片尺寸）中的一兩項，看 `markdown.rs` 的擴充方式是否撐得住。
