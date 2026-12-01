# Circle to Gemini (Windows Desktop)

輕量級 Windows 桌面圈選截圖、本地 OCR 逐字選取、原地覆蓋翻譯、LaTeX / KaTeX 公式辨識與多模態 AI 對話助手，基於 **Tauri v2 (Rust + React 19 / TypeScript + Tailwind v4)** 建置。

> **下載與安裝**：可直接前往本專案的 **[Releases](https://github.com/kelvinlinkk/circle-to-gemini/releases)** 頁面下載獨立 Windows 執行檔（`circle-to-gemini.exe`），無需自行編譯。

## 核心功能

1. **三合一智慧選取浮層（支援全域自訂熱鍵，再按一次即收回）**
   - **自由圈選（本地毫秒級視覺物體貼齊）**：四色漸層流光筆跡，透過本地電腦視覺分割（2-Means 背景聚類 + Sobel 邊緣對齊 + 連通元件孔洞填補）自動識別並框住所圈物體、卡片、縮圖或公式，並支援 8 向微調與暗處直接重畫。
   - **矩形框選**：切換矩形模式或按住 `Shift` 拖曳進行像素級手動框選。
   - **視窗自動吸附**：透過 Win32 `DwmGetWindowAttribute` 精準偵測各視窗邊界，懸停預覽、單擊選取。

2. **單一整合式智慧工具列與情境感知建議卡片**
   - **智慧情境建議（~40ms 本地即時判斷）**：圈選後自動偵測內容類型並動態提供客製化一鍵動作——商品自動推薦「購物比價／外幣換算／查評價」、日程自動提供「加入 Google 日曆／匯出 `.ics` 行事曆」、地址提供「Google Maps 導航」、網址／arXiv 直接開啟、單位（`°F`/`inch`/`lb` 等）即時本地換算複製、程式碼／錯誤提供診斷修復，數學公式自動推薦轉為 LaTeX。
   - **原地逐字反白 OCR（~40ms）**：使用 Windows 原生 WinRT `Windows.Media.Ocr` 毫秒級擷取字詞座標，支援直接在圖片上拖曳反白、雙擊選取整行，並於選字旁浮出 `複製 | 網頁搜尋 | 問 AI`；亦支援一鍵切換 AI 視覺精準重辨。
   - **原地覆蓋翻譯**：即時採樣原圖邊界真實底色與估算字級進行無縫覆蓋，防重疊排版，支援多語系切換與對照原圖按鈕。
   - **Σ 公式轉 LaTeX / KaTeX**：快速辨識圖片中的數學公式並自動複製，內建即時 KaTeX 渲染預覽、可編輯原始碼框，以及 `純 LaTeX` / `$...$` / `$$...$$` 一鍵複製與轉入對話面板推導。
   - **無損複製與儲存**：`Ctrl+C` 智慧複製（譯文／文字／LaTeX／無損 PNG）、`Ctrl+S` 儲存至 `圖片\CircleToGemini\`（保留選區不中斷流程）。

3. **多引擎對話面板**
   - **Gemini API 模式**：填入個人申請之官方 Gemini API Key，支援串流回覆、KaTeX 數學公式、程式碼複製與 Search Grounding 來源連結。
   - **本機 CLI 模式**：可選擇串接使用者本機已安裝並授權之相容 AI CLI 工具，並動態偵測可用模型清單與支援多輪對話、`+ 追加圈選` 多圖提問。
   - **網頁側邊小視窗（獨立全域快捷鍵，預設 `Alt+W`）**：可一鍵於使用者本機瀏覽器以獨立精簡視窗開啟網頁版對話或圖片搜尋。

4. **系統級穩定性與低干擾設計**
   - **單一實例鎖定**：透過 Win32 Named Mutex + Event 避免重複啟動與熱鍵衝突，重複點擊捷徑時自動喚醒既有常駐實例。
   - **開機靜默常駐（`--autostart`）**：登入 Windows 時背景常駐系統匣；隱藏浮層自動啟用滑鼠穿透，預設不強制置頂，不干擾其他視窗操作。

## 系統需求

- Windows 10 / 11 (x64)
- Microsoft Edge WebView2 Runtime（Windows 11 內建）
- 如需從原始碼編譯：Node.js 20+、`pnpm`、Rust Toolchain (MSVC)

## 從原始碼開發與建置

```powershell
# 安裝前端相依套件
pnpm install

# 開發模式
pnpm tauri dev

# 建置獨立優化版 Windows 執行檔 (.exe)
pnpm tauri build --no-bundle
```

獨立執行檔輸出路徑：`src-tauri/target/release/circle-to-gemini.exe`

## 免責與商標聲明 (Disclaimer & Trademarks)

- 本專案為個人獨立開發之**非官方開源工具**（MIT License），與 Google LLC、Microsoft Corporation 或任何第三方公司**均無任何隸屬、合作、授權或背書關係**。
- 文中提及之所有商標、服務標章與產品名稱（包含但不限於 Gemini、Google、Windows、Chrome 等）均歸其各自權利人所有，僅為說明相容性與介接對象之合理指稱（Nominative Use）。
- 使用者於連接任何第三方 API、本機 CLI 工具或網頁服務時，須自行遵守該服務之使用條款（Terms of Service）、速率限制與隱私規範；本軟體按「現狀（AS IS）」提供，不附帶任何明示或默示擔保。
