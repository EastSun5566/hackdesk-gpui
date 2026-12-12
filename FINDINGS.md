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

**結論：** CodeMirror live preview 的兩個核心機制，在原生 GPUI 上大約 1,500 行（不含測試；加上 Mermaid、數學後約 1,900 行）就能做到可用。難點不在 GPUI，而在 offset 對照表和 Markdown 範圍的計算，這部分是純 Rust 邏輯，容易測試。

## 遷移前的可行性實驗（spikes）

### A. Mermaid 和數學：原生畫得出來

![游標在 Mermaid 區塊內：上面是原始碼，下面是預覽](docs/cursor-in-mermaid.png)

- **Mermaid**：用 [pele-rs](https://github.com/nexmoe/pele-rs)，它是 HackDesk 目前在 JS 端所用 pele 的 Rust 版。它輸出 SVG，再用 resvg 轉成點陣圖，貼進 GPUI。中文標籤正常。
- **數學**：用 katex-native。它是 KaTeX 版面的 Rust 實作，內含 KaTeX 字型，可以直接點陣化。
- 和 HackDesk 一樣，游標不在區塊內時顯示圖，游標進入區塊時顯示原始碼，圖改到原始碼下方預覽。點圖會把游標放到區塊開頭（測試：`clicking_a_diagram_reveals_its_source`）。
- 渲染時間：Mermaid 每張 6–14 ms，數學每式 0.5–0.7 ms。結果依原始碼與寬度快取，之後只需貼圖。**風險：** 第一次渲染在主執行緒上，一份有很多張圖的筆記在開啟時會卡。正式版要改成背景執行緒渲染，完成前先顯示佔位框。
- 還沒做：行內數學 `$x$`。它要跟文字排在同一行，需要把圖片當成行內元素排版；GPUI 的 `shape_text` 不支援這個，要自己把一行拆段排。

### A'. 簡報：用系統 webview，可行

![GPUI 標題列加上 WebKitGTK 簡報](docs/webview-slides.png)

- reveal.js 簡報不值得重寫，所以改用 wry 0.58（Tauri 的 webview 函式庫）把系統 webview 嵌在 GPUI 視窗裡。RSCode 用同樣的方式顯示 VS Code 的 webview。範例：`cargo run --example webview`。
- Linux 上確認可行：GPUI 的標題列加上 WebKitGTK 畫出的簡報，方向鍵翻頁正常，中文、emoji 和 CSS 動畫也正常。
- 遇到的坑：
  - GPUI 在 X11 上給的是 XCB 視窗 handle，wry 要的是 Xlib，所以要自己轉換。
  - Linux 上要 `gtk::init`，而且每 16 ms 跑一次 `gtk::main_iteration_do`。
  - 不支援 Wayland，RSCode 也一樣。
- 還沒驗證：macOS（WKWebView）和 Windows（WebView2）、調整視窗大小時 webview 是否跟著改大小，以及焦點在 GPUI 和 webview 之間切換。

### B. 長文件：虛擬化之後，一般筆記遠低於一幀

做了兩件事：

1. `Analysis` 加上每行的索引，記錄哪些行內樣式和語法碰到該行。之前每行都要掃整份文件，所以是 O(行數²)。
2. 只排版畫面內的行和游標所在行。其他行沿用上次排版時的高度（第一次看到時先當一行高），只記錄位置。這跟 Zed 與 `gpui::list` 的作法相同，但不用拆成多個 element，所以點擊和跨行選取的邏輯不變。

| 每次按鍵（release，含重新解析與重畫） | 之前 | 之後 |
|---|---|---|
| 440 行、8 KB | 1.8 ms | 0.8 ms |
| 4,400 行、82 KB | 45.5 ms | 3.2 ms |
| 44,000 行、821 KB | 超過 1 秒 | 45 ms |

- 44,000 行時剩下的成本主要是每次編輯都重新解析整份文件（10–30 ms），其次是每幀為每一行記錄位置（約 5 ms × 2）。要再快，需要：
  - 增量解析：只重新解析被改到的區塊。
  - 用樹狀結構（像 Zed 的 `SumTree`）存每行的高度。
  HackMD 的筆記很少到這個長度，所以列為之後的工作，不是阻礙。
- 測試 `only_lines_in_view_and_the_cursor_line_are_shaped` 確認兩件事：畫面外的行不排版，游標行在畫面外時位置仍正確。
- 副作用：沒看過的行高度是估計值，第一次捲過長段落時捲軸長度會微調，Zed 也是這樣。

### C. 只能在 Mac 上確認的事

雲端只有 Linux。以下請在 Mac 上 `cargo run` 後逐項確認：

- [ ] 注音、拼音輸入：組字時有底線，選字窗出現在游標旁（`bounds_for_range`），確認後文字正確。
- [ ] 在組字中按方向鍵、Esc、Backspace：行為跟 TextEdit 一致，不會留下殘字。
- [ ] 中文粗體：`**粗體**` 在 PingFang 下真的變粗。Linux 上不會，因為 GPUI 不合成粗體。
- [ ] Cmd+C/V/Z/Shift+Z/S/A 與 Cmd+←/→ 都正常。Option+方向鍵目前沒有綁定，這是預期的。
- [ ] Retina 上 Mermaid 和數學圖清晰（目前以 2 倍解析度點陣化）。
- [ ] `cargo run --example webview`：WKWebView 簡報顯示、翻頁、調整視窗大小。
- [ ] 打字和捲動的手感，以及 release build 的啟動時間。

### D. Vim、Emacs、Helix、Kakoune 模式

HackDesk 現在用 4 個 CodeMirror 套件：`@replit/codemirror-vim`、`@replit/codemirror-emacs`、`codemirror-helix`、`codemirror-kakoune`。Rust 這邊的選項如下：

| 選項 | 授權 | 能不能直接用 |
|---|---|---|
| [modalkit](https://crates.io/crates/modalkit) 0.0.32 | Apache-2.0 | 可以。內建 vim、emacs、kakoune 鍵位，把按鍵轉成抽象的編輯動作。 |
| Zed 的 `crates/vim` | GPL-3.0-or-later | 不行。它綁在 Zed 的 `editor` 和 `workspace` crate 上，只能參考行為；授權與 HackDesk 的 AGPL-3.0 相容。 |
| helix-core | MPL-2.0 | 不行。沒有發布到 crates.io，鍵位在 helix-term 裡，跟它的 UI 綁在一起。 |

已用 modalkit 做小實驗，確認按鍵會變成動作：

```
vim   d2w   → Edit(Motion(WordBegin(Little, Next)))，count = 2
vim   ci"   → Edit(Range(Quote('"')))
emacs C-k   → Edit(Delete, Motion(LinePos(End)))
kak   w d   → Selection(Resize(Motion(WordBegin))) 然後 Edit(Delete, Selection)
```

**建議：**

- 用 modalkit 負責「按鍵 → 動作」。需要兩樣東西：
  - 把 GPUI 的 `Keystroke` 轉成 modalkit 的 `TerminalKey`（crossterm 型別）。
  - 寫一個解譯器，把 modalkit 的動作套用到 `Document` 上：移動、文字物件、暫存器、重複。這是主要工作量。
- Helix 沒有現成鍵位。它的模型與 kakoune 接近，可以在 modalkit 的 kak 鍵位上改出一套。
- modalkit 還在 0.0.x，API 可能變動。遷移時先寫特性測試，涵蓋 HackDesk 現有的模式行為（`electron/e2e/` 和 `helix-pending-keys.ts`），再拿這些測試驗證新實作。

## 數字

| 項目 | 結果 |
|---|---|
| 程式碼 | src 約 1,900 行（不含測試）；editor.rs 約 970 行最大 |
| 乾淨的 release build | 4 分 16 秒（4 核心），執行檔 40 MB（未 strip，含 pele、katex 字型） |
| 改一個檔案後的 debug build | 約 12 秒 |
| `target/` 大小 | 約 8.5 GB（debug 加 release） |
| 每次按鍵 | 見上面 B 的表格 |

## 遇到的 GPUI 缺口與坑

- **中文粗體在 Linux 上不會變粗。** 系統的中文字型（文泉驛）沒有粗體字重，GPUI 也不會合成粗體。Quiet 為此自己補了 `0110-synthetic-bold.patch`。macOS 的 PingFang 有粗體，需要在 Mac 上確認。
- **`KeyBinding::new("secondary-s")` 會 panic。** 0.3.0 的 `KeyBinding::new` 不接受 `secondary-`，要自己依平台換成 `cmd-` 或 `ctrl-`。
- **crates.io 的 0.3.0 比 GitHub `main` 舊。** headless 截圖要開 `test-support` feature；`main` 上的 `headless-renderer` feature 和平台 crate 改名都還沒發布。升到下一版要照 `RELEASE_NOTES.md` 調整。
- **headless 截圖很好用。** `HeadlessAppContext` 加 `current_headless_renderer` 可以在沒有螢幕的環境畫出 PNG，適合讓 agent 自己檢查畫面，作用類似 HackDesk 的 `pnpm render:preview`。
- Quiet 的 93 個 GPUI patch，是做完一個成熟筆記 app 會遇到的問題清單。CJK 換行、IME、字型 fallback、剪貼簿 HTML，在這個 prototype 之後都可能需要處理。

## 還沒驗證、還沒做的

- **Mac 上的實際操作**：見上面 C 的清單。
- **游標自動捲動**：打字或移動超出畫面時不會自動捲動。虛擬化後更明顯：用上下鍵移到畫面外的行時，游標會落在該行開頭。
- **背景渲染圖表**、**行內數學**、**增量解析**：見上面 A 和 B。
- **其他功能**：雙擊選字、拖放、深色模式、表格、圖片、HackMD 專屬語法、協作同步都還沒做。
- **跨換行的選取畫法**是簡化版。
- **授權**：這個 prototype 用 MIT。HackDesk 是 AGPL-3.0，正式遷移時新的 codebase 應該跟著用 AGPL-3.0。

## 建議的下一步

1. 在 Mac 上跑一遍 C 的清單。
2. 建立遷移清單：從 `electron/e2e/` 的 E2E specs 和 `src/lib/` 的單元測試，列出每個功能和它的測試，作為功能一致的驗收標準。
3. 先移植不需要 UI 的核心，做成 Rust crate：設定、workspace 和檔案、HackMD API 與同步、Markdown 分析。
