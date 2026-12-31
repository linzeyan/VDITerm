# VDITerm

給沒有 GPU 的 Windows 虛擬桌面（VDI）用的終端機，可以開 WSL、PowerShell 和[其他 shell](#其他-shell)。Windows Terminal 在沒有 GPU 的 VDI 上打字會吃滿一個核心；VDITerm 用 CPU 畫，而且只重畫有變的格子。

- 分頁、分割窗格、搜尋、同時輸入到每個窗格
- 重開或斷電後，分頁、窗格和資料夾都會恢復
- 分頁上看得出哪個在跑、跑完了、失敗了，或在等你回答；Claude Code 不用設定就會回報
- 貼上或拖進來的 Windows 路徑，在 WSL 和 Git Bash 裡自動變成它們的寫法
- 左邊的檔案列表跟著 shell 換資料夾
- 可以打開[虛擬機](#虛擬機)功能，不靠 WSL 開 Linux（預設關閉）
- 介面是正體中文，快捷鍵都可以改

產品頁：<https://linzeyan.github.io/VDITerm/>

## 安裝

1. 從[最新的發行版](https://github.com/linzeyan/VDITerm/releases/latest)下載 `vditerm-<版本>-windows-amd64.zip`。
2. 解壓縮到一個自己能寫入的資料夾，例如「下載」裡的 `VDITerm`。設定和更新都會寫在這裡，所以不要放在 `C:\Program Files`。
3. 執行 `VDITerm.exe`。程式沒有簽章，Windows 第一次可能會顯示「Windows 已保護您的電腦」，按「其他資訊」，再按「仍要執行」。

需要 64 位元（x64）的 Windows。要開 WSL 的話，得是 WSL 2，Linux 核心 5.3 以上，裡面要有 `bash`。

不想用了，把整個資料夾刪掉就好。

## 更新

- **自動**（預設）：打開 10 秒後和之後每 24 小時檢查一次 GitHub 的發行版，有新版就在背景下載、裝好。「∨」上出現藍點，選單裡多一個「重新啟動以更新」；不按的話，下次打開就是新版。
- **手動**：設定裡把「自動更新」關掉，就不會自己連線。按「檢查更新」，有新版時按鈕變成「下載並安裝」，裝好後變成「重新啟動」。

更新只換 `VDITerm.exe`，不動 `settings.txt`，也不會中斷正在執行的程式。[虛擬機](#虛擬機)用的 `vm.exe` 由它自己更新。重新啟動時分頁和窗格會恢復，程式要重新執行；還有程式在跑會先問（可以在設定關掉）。下載的程式和發行版列出的 SHA-256 不同就不會安裝。更新失敗的原因寫在設定的「更新」那一區。

## 快捷鍵

這些是預設值，都可以在設定裡改。

| 名稱 | 預設 | 作用 |
|---|---|---|
| 新分頁 | Ctrl+Shift+T | 用預設的 shell 開新分頁 |
| 新分頁：WSL、PowerShell | Ctrl+Shift+1、Ctrl+Shift+2 | 用指定的 shell 開新分頁 |
| 關閉分頁 | Ctrl+Shift+W | 關閉整個分頁，包含裡面所有窗格 |
| 關閉窗格 | Alt+Shift+W | 關閉目前的窗格；最後一個窗格關掉就關分頁 |
| 左右分割 | Alt+D | 在右邊開新窗格，用同一種 shell、同一個資料夾 |
| 上下分割 | Alt+Shift+D | 在下面開新窗格，用同一種 shell、同一個資料夾 |
| 收合窗格 | Alt+Z | 把目前的窗格收起來，空間讓給其他窗格，裡面的程式繼續跑；再按一次就叫回來，和其他窗格並排 |
| 佔滿分頁 | Alt+X | 讓目前的窗格佔滿整個分頁，其他的收起來；再按就換下一個佔滿 |
| 到左邊、右邊、上面、下面窗格 | Alt+Left、Alt+Right、Alt+Up、Alt+Down | 在看得到的窗格之間切換；只看得到一個窗格時按鍵會送進程式 |
| 複製 | Alt+C、Ctrl+Shift+C | 複製選取的文字；選取時就已經自動複製 |
| 貼上 | Alt+V、Ctrl+Shift+V | 貼上 |
| 清空窗格 | Alt+K | 清掉目前窗格的畫面和捲動紀錄。程式還在跑也能用 |
| 搜尋 | Ctrl+Shift+F | 搜尋；輸入大寫字母才分大小寫 |
| 設定 | Ctrl+, | 開關設定 |
| SSH 主機 | Ctrl+Shift+H | 列出 WSL 裡 `~/.ssh/config` 的主機，選一個就開新分頁連線 |
| 檔案 | Ctrl+Shift+E | 開關左邊的檔案列表 |
| 重新打開分頁 | Ctrl+Shift+Z | 打開剛才關掉的分頁，包含名稱、分割和每個窗格的資料夾；程式不會重新執行。可以連按，最多 10 個 |
| 同時輸入 | Ctrl+Shift+B | 打的字、貼上的內容送到這個分頁每個看得到的窗格，這時它們都是橘框。再按一次、換分頁，或收合到只剩一個窗格就關閉 |
| 另存捲動紀錄 | Ctrl+Shift+S | 把目前窗格的捲動紀錄和畫面存成文字檔 |
| 下一個、上一個分頁 | Ctrl+Tab、Ctrl+Shift+Tab | 切換分頁 |
| 分頁 1 到 9 | Ctrl+1、Ctrl+2、Ctrl+3、Ctrl+4、Ctrl+5、Ctrl+6、Ctrl+7、Ctrl+8、Ctrl+9 | 切換到第幾個分頁 |

關閉窗格、分頁或視窗時，裡面還有程式在執行才會問一次：Enter 關閉，Esc 取消。不想被問，在設定裡把「有程式在執行時先問」關掉。最後一個分頁關掉，視窗就關閉。

shell 結束（`exit`、`logout`、Ctrl+D）時窗格馬上自己關閉，不會問。還沒出現提示字元就失敗，或是 WSL 自己停掉時會留著，讓你看完訊息，按任意鍵才關閉。

### Claude Code 和 shell 放在同一個分頁

1. 在 Claude Code 裡按 Alt+Z：它收起來繼續跑，換成同一個資料夾的新 shell。它的狀態看[分頁上的記號](#分頁上的記號)。
2. 要一起看按 Alt+Z，左右並排；只看一邊按 Alt+X，兩邊輪流佔滿分頁。
3. 在 shell 裡 `exit`，Claude Code 就回到佔滿整個分頁。

不限 Claude Code，vim、`top`、ssh 也一樣。分頁裡只有一個窗格又沒有程式在執行時，Alt+Z 會送進 shell；只有一個窗格時，Alt+X 一律送進程式。

### Claude Code 用 Ctrl+Enter 發送

在 Claude Code 的設定資料夾（預設 `~/.claude`）放 `keybindings.json`，存檔後開著的也會立刻套用：

```json
{
  "bindings": [
    { "context": "Chat", "bindings": { "enter": "chat:newline", "ctrl+enter": "chat:submit" } }
  ]
}
```

之後 Enter 只換行。`/` 指令也要按 Ctrl+Enter 才執行，選單開著時用 Tab 補完。Ctrl+Enter 和 Enter 分不出來的終端機不能這樣設，訊息會送不出去；v0.2.1 和更早的 VDITerm 也是。

### 固定的按鍵

這些不能改：

| 按鍵 | 作用 |
|---|---|
| Shift+Enter | 在 Claude Code 裡換行 |
| Ctrl+Enter | 在 shell 裡和 Enter 相同。Claude Code 分得出來，可以[設成用它發送](#claude-code-用-ctrlenter-發送) |
| Ctrl+Backspace | 刪一個字詞 |
| Shift+PageUp、Shift+PageDown | 往上、往下捲一頁 |
| Enter、Shift+Enter | 搜尋時：往上找、往下找。右邊的「3／120」是從最上面算起的第 3 個，共 120 個；畫面上每一個都會標成橘色 |
| Esc | 關閉選單、搜尋、設定或虛擬機面板；取消改名、關閉、貼上 |
| 上、下、Enter | 在 SSH 主機的清單裡選、連線。直接打字會篩選，例如 `stg 2` |

## 滑鼠

| 操作 | 作用 |
|---|---|
| 點分頁 | 切換分頁 |
| 拖曳分頁 | 改變順序 |
| 點兩下分頁 | 改名，Enter 確定。名稱清空就恢復成程式自己的標題 |
| 點分頁的 ×、在分頁上按中鍵 | 關閉分頁 |
| 點「+」 | 用預設的 shell 開新分頁 |
| 點「∨」 | 選單：開 shell、虛擬機（打開後才有）、SSH 主機、重新打開分頁、檔案、收合窗格、同時輸入、另存捲動紀錄、設定 |
| 拖曳分頁列的空白處、點兩下空白處 | 移動視窗、最大化或還原 |
| 點窗格 | 切換窗格；藍框是目前的窗格 |
| 拖曳窗格之間的線 | 調整窗格大小，最小 20 欄 × 4 列。放開後文字才重新排列 |
| 拖曳、點兩下、點三下 | 選取文字、一個字詞、一整行，放開就複製。拖到窗格上緣或下緣外會自動捲動 |
| 拖曳窗格右邊的捲軸 | 捲動；有捲動紀錄才會出現 |
| Ctrl+點網址 | 用瀏覽器打開；按住 Ctrl 時網址會出現底線。只支援 http 和 https |
| Ctrl+滾輪 | 調整文字大小 |
| 右鍵 | 貼上 |
| 把檔案拖進窗格 | 打出它的路徑 |
| 按住 Shift 再操作 | 在 Claude Code 這類自己處理滑鼠的程式裡，改用終端機的選取和貼上 |

## 貼上

- **Windows 路徑**：在 WSL 窗格會變成 WSL 的寫法，例如 `C:\Users\me\a b.txt` 變成 `'/mnt/c/Users/me/a b.txt'`，`\\wsl.localhost\Ubuntu\home\me` 變成 `/home/me`。拖進來的檔案、在檔案總管複製的檔案、複製的路徑文字都一樣。文字要整段都是路徑才會轉（一行一個），夾在句子裡的不動；沒有引號又有空白的，要真的有那個檔案才會轉；網路上的（`\\nas\…`）不會去查，請加引號。Git Bash 窗格變成 `/c/Users/me/…`。PowerShell、命令提示字元和其他程式保持原樣，拖進來的檔案需要時會加引號。
- **多行文字**：PowerShell 和命令提示字元分不出貼上和打字，會把每一行直接執行，所以先問一次並列出前 6 行，在裡面用 ssh 或 vim 時也一樣。WSL 的 bash 和 Claude Code 分得出來，不會問。

## 檔案

Ctrl+Shift+E 打開，用法和 VS Code 的檔案總管一樣。關著的時候不會讀任何檔案。

| 操作 | 作用 |
|---|---|
| 切換窗格、在 shell 裡 `cd` | 列表跟著換到那個資料夾 |
| 點資料夾 | 展開、收合。連結也可以展開，直接指到別台電腦的除外 |
| 點兩下檔案 | 把路徑打進窗格 |
| 右鍵 | 貼上路徑、複製路徑、cd 到這裡、在這裡開新分頁、只看這個資料夾、在檔案總管顯示。在空白處按是指整個列表的資料夾 |
| 點最上面的路徑 | 改成別的資料夾，Enter 確定，`~` 可以用 |
| 「↑」、「只看這個資料夾」、改路徑 | 只換列表，shell 不動。這時列表不再跟著 shell，按「回到目前窗格的資料夾」才會繼續跟 |
| 拖曳右邊的邊界 | 調整寬度 |

每次 shell 出現提示字元、切換窗格、回到這個視窗、Claude Code 做完一件事時會重新讀；其他時候按重新整理。ssh 連到別台時，列出的還是本機的資料夾。

## 其他 shell

除了 WSL 和 PowerShell，「∨」選單和設定的「預設 shell」也會列出電腦裡裝了的這些，沒裝的不會出現：

| shell | 分割時同一個資料夾、檔案列表 | [分頁上的記號](#分頁上的記號)、關閉前先問 |
|---|---|---|
| PowerShell 7 | 有 | 有 |
| Git Bash | 有 | 有 |
| 命令提示字元（cmd） | 有 | 會先問；沒有完成和失敗的記號 |

其他的 shell，或裝在特別位置的，在設定的「預設 shell」按「選擇其他程式」選它的 `.exe`：

- 選了就成為預設，也會留在選單裡，可以選好幾個。不要了就按「移除」，不會刪掉程式。
- 選到上面那些 shell，會自動帶好參數。例如 Git Bash 選 `git-bash.exe` 或它的 `bash.exe` 都可以。
- 其他程式不帶參數直接執行。會不會跟著資料夾、有沒有記號、關閉前問不問，要看它自己會不會回報。
- 程式被移走或刪掉時，開窗格會說找不到，VDITerm 和其他分頁不受影響。

## 虛擬機

用 `vm.exe` 建立和使用 Linux 虛擬機（Ubuntu、Debian、Fedora、Arch、Alpine、Rocky、AlmaLinux、openSUSE），不需要管理員權限，也不需要 WSL。預設關閉，在設定的「虛擬機」打開。

第一次打開時還需要兩樣東西。沒有的話會問，可以直接下載，也可以選電腦裡已經有的：

| 需要的 | 下載後放在 | 也可以選 |
|---|---|---|
| `vm.exe` | `VDITerm.exe` 旁邊 | 別的資料夾裡的 `vm.exe` |
| QEMU，約 48 MB，解開後約 140 MB | `%USERPROFILE%\.local\share\vm\`，和虛擬機放在一起 | `qemu-system-x86_64.exe`，或下載好的 `qemu-11.2.0-1-windows-amd64.zip` |

- 沒有 `vm.exe` 就打不開這個功能。QEMU 可以晚一點再說，要建立或開啟虛擬機時會再問一次，選好後接著做。
- 按了「下載」才會連線。之後 `vm.exe` 會自己更新（只在有虛擬機開著時檢查，每天一次），和 VDITerm 自己的更新無關。更新後，開著的虛擬機要關機再開才會用新版。新增虛擬機時如果它太舊，會先更新再接著做。
- 設定的「虛擬機」看得到現在用哪一份 `vm.exe`，可以換成自己選的，或換回下載的；也看得到它的版本，可以按「檢查更新」，或關掉它的自動更新。

打開後會多出這些：

| 位置 | 內容 |
|---|---|
| 「∨」選單 | 列出每一台和它的狀態，點了就開新分頁；沒開機會先開機。「管理虛擬機」打開右邊的面板，設定裡也有同一個按鈕 |
| 面板 | 每一台的狀態、規格、硬碟用量，以及打開、開機、關機。「新增虛擬機」可以選系統、名稱（不寫就是系統的名稱）、使用者名稱（不寫就是 `dev`）、CPU、記憶體、硬碟和初始化腳本。名稱和使用者建立後不能改。建立失敗時，填過的內容會留在面板裡，改好再按一次。左上角的「←」回到設定 |
| 面板的「調整」 | 改 CPU、記憶體、硬碟（硬碟只能加大），看和新增 port，執行或重跑初始化腳本，強制關機，刪除 |
| 分頁和窗格 | 和 WSL 一樣：分割、同一個資料夾、狀態記號、重開後恢復。也可以當預設 shell |
| 檔案列表 | 直接列出虛擬機裡的檔案。沒開機時不會為了列檔案去開機 |
| 貼上和拖曳 | `C:\` 的路徑變成 `/mnt/c`，虛擬機自己的磁碟機（例如 `V:\home\dev`）變成 `/home/dev`。其他磁碟機虛擬機看不到，保持原樣 |

- 關掉分頁或 VDITerm，虛擬機會繼續開著，要自己關機。關機前如果 VDITerm 的窗格裡還有程式在執行，會先問。
- CPU 和記憶體要下次開機才生效，硬碟馬上變大。
- 虛擬機裡的程式開始監聽後，Windows 的 `localhost` 同一個 port 就連得到。Windows 已經在用的 port 會標成橘色，可以新增別的，例如 `8080:80`。
- 初始化腳本是 Windows 上的 `.sh` 檔，建立虛擬機時選了就會執行一次，之後也可以按「調整」裡的「執行初始化腳本」。會開新分頁，在腳本所在的資料夾執行，看得到輸出。
- 腳本失敗，或跑到一半分頁關了、電腦斷電，虛擬機會標成「初始化沒做完」，按「重跑初始化」就會從頭再跑一次同一個腳本。開機時不會自己重跑。
- 刪除虛擬機會再問一次，要用滑鼠按「刪除」，按 Enter 不會刪。
- 把功能關掉只是不顯示，不會關機，也不會刪除。這時存著的虛擬機分頁會改開 WSL。

## 分頁上的記號

提醒你別的分頁或收起來的窗格有事。完成、失敗和提示音切過去看就會消失；程式自己回報的「執行中」和「在等你回答」，會留到狀態改變。視窗不在最前面時，工作列圖示也會閃。滑鼠停在分頁上會顯示它的意思。

| 記號 | 意思 |
|---|---|
| 藍色空心環 | 執行中 |
| 綠色實心圓 | 完成 |
| 紅色叉 | 失敗 |
| 橘色三角 | 在等你回答，或程式發出提示音 |

Claude Code 2.1.295 以後會自己回報這些狀態，不用設定。一般指令在別的分頁跑完時顯示完成，失敗就顯示失敗；用 Ctrl+C 停掉的不算。

## 重開後恢復

分頁、名稱、分割、每個窗格的資料夾會隨時存在 `VDITerm.exe` 旁邊的 `settings.txt`，下次打開就恢復，直接斷電也一樣。裡面執行的程式和捲動紀錄不會恢復，收起來的窗格會變回並排。

同時開兩個 VDITerm 時，只有先開的那個會存和恢復。用 Ctrl+Shift+W 把分頁都關掉，下次就從一個新分頁開始。

## 設定

從「∨」選單或 Ctrl+, 打開。改了立即生效，和分頁存在同一個 `settings.txt`。

| 名稱 | 內容 |
|---|---|
| 文字大小 | 67% 到 200% |
| 列高 | 字型本來列高的 80% 到 200%，一次 10%。小於 100% 時，字的最上面或最下面可能被切掉 |
| 字距 | 每個字之間多 0 到 8 像素 |
| 內距 | 文字和窗格邊緣之間留 0 到 20 像素，預設 8 |
| 游標 | 方塊、直線或底線。程式自己指定時照它的 |
| 配色 | Dark+、Tango Dark、Campbell、One Half Dark |
| 預設 shell | WSL、PowerShell、[其他 shell](#其他-shell)，或一台虛擬機，用在開視窗、「+」和「新分頁」。「選擇其他程式」可以加自己的 |
| 字型 | 從系統安裝的等寬字型選。沒選過時依序用 Cascadia Mono TC、Cascadia Mono、Consolas |
| 捲動紀錄 | 每個窗格保留幾行：1 萬、5 萬、10 萬（預設）、20 萬。改少時，多出來的舊內容會立刻丟掉 |
| 關閉 | 「有程式在執行時先問」的開關，預設開。關掉後，關閉窗格、分頁、視窗和重新啟動都不問 |
| 更新 | 「自動更新」的開關，還有手動檢查，見[更新](#更新) |
| 虛擬機 | 開關，預設關；用下載的或自己選的 `vm.exe`，它的版本和更新；管理虛擬機。見[虛擬機](#虛擬機) |
| 快捷鍵 | 點一個，再按新的按鍵。要含 Ctrl 或 Alt，或是 F1 到 F12。Esc 不改，Backspace 不設按鍵 |

捲動紀錄寫滿 10 萬行約用 4 到 20 MB 記憶體，看每行多長、顏色多不多，每個窗格分開算。Alt+K 或關掉窗格就會釋放。視窗變窄時行數會變多，超過上限的舊內容在下一次有輸出時丟掉。要用按鈕以外的行數，關掉 VDITerm 後在 `settings.txt` 寫 `scrollback=30000`，可以是 10000 到 200000。

一組按鍵只能給一個快捷鍵：設給新的，原本那個就變成「無」。

## 開發

用 Rust 寫成，在 Mac 或 WSL 編譯出 Windows 的程式。工具的版本寫在 `mise.toml` 和 `rust-toolchain.toml`，先裝好 [mise](https://mise.jdx.dev/)；在 Mac 上跑測試還需要 Docker。`make` 會列出所有指令。

| 指令 | 作用 |
|---|---|
| `make setup` | 安裝工具和 push 前的檢查 |
| `make build` | 編譯 `VDITerm.exe`，放在 `target/x86_64-pc-windows-gnu/release/` |
| `make test` | 單元測試；Mac 上在 Linux 容器裡跑 |
| `make check` | 格式、clippy 和測試，push 前跑這個 |
| `make fmt` | 排好格式 |
| `make unit` | 把單元測試編成 Windows 程式 `build/unit/unit.exe`，可以拿到別台 Windows 跑 |

下面這些要啟動 Windows 的程式，只能在 WSL 裡跑。檔案放在 Windows 的 `Downloads\VDITerm\`，用 `WINDOWS=/mnt/…` 可以換地方。

| 指令 | 作用 |
|---|---|
| `make dist` | 編譯後放到 `Downloads\VDITerm\`，不會動到 `settings.txt` |
| `make test-windows` | 同一組單元測試在 Windows 上跑，多幾個只有 Windows 才能測的 |
| `make drive WHAT="copying two-windows panes folding closing files saving"` | 用真的視窗檢查複製和貼上、同時開幾個視窗時分頁怎麼存、窗格和設定、收合窗格、關閉時問不問和有沒有留下東西、檔案列表和 SSH 主機、另存，有錯會列出 `FAIL` |
| `make drive WHAT=shells` | 開這台電腦有的 PowerShell 7、Git Bash 和命令提示字元，再選自己的程式當 shell、拿走它、移除它。沒裝的會列出 `SKIP` |
| `make drive WHAT="stress-held stress-repeated stress-full"` | 把每個功能重複操作，量 CPU 和記憶體並截圖 |
| `make drive WHAT=soak-60` | 同時跑好幾個分頁，把常用的操作重複 60 分鐘，看記憶體和 handle 有沒有一直增加 |
| `make drive WHAT=machines` | 從第一次打開開始：下載 `vm.exe` 和 QEMU（用本機的假發行版，不連 GitHub），建立一台虛擬機，把功能用過一遍再刪掉，約 3 分鐘，第一次還要下載約 330 MB 的 Debian。要先在 `../vm` 跑過 `make build build/qemu-11.2.0-1-windows-amd64.zip`；用自己的資料夾，不會動到你的虛擬機 |
| `make drive WHAT=old-vm` | 用假的舊版 `vm.exe` 新增虛擬機：會先更新它再接著做，沒有新版本時只試一次並說明原因。不會真的建立虛擬機 |
| `make drive WHAT=updating` | 從頭到尾更新一次：檢查、安裝、重新啟動、自動更新。用本機的假發行版，不連 GitHub |

`make drive` 的視窗都開在看不見的桌面，不會出現在畫面上，SSH 也是假的，不會連到主機。`copying` 會蓋掉剪貼簿的內容，而且 Windows 鎖定時不能測。其他用法在 `examples/drive.rs` 檔頭。

### 發行新版

1. `make bump VERSION=0.2.0`，改 `Cargo.toml` 和 `Cargo.lock` 的版本。
2. `make release VERSION=0.2.0`，跑完所有檢查，再用發行的設定編譯一次，檔案在 `build/package/`。
3. commit，然後 `git tag v0.2.0`，號碼要和 `Cargo.toml` 相同。push commit 和 tag。

push `v` 開頭的 tag 後，`.github/workflows/release.yml` 會測試、編譯並建立發行版，裡面有兩個檔案：

- `vditerm-<版本>-windows-amd64.zip`：`VDITerm.exe` 和 `LICENSE`
- `latest.txt`：版本，和 `VDITerm.exe` 的 SHA-256

自動更新先讀 `latest.txt`，再下載 zip，所以兩個都不能少，也不能改名。打開中的 VDITerm 最晚 24 小時內會裝好。

## 授權

[GPL-3.0](LICENSE)。

## 贊助

贊助完全自願，不會解鎖任何功能。除了 Ko-fi，也可以用 [USDT 或 BTC](https://linzeyan.github.io/zh-tw/support/)。

<a href="https://ko-fi.com/C7A32D2NFU"><img height="36" src="https://storage.ko-fi.com/cdn/kofi6.png?v=6" alt="Buy Me a Coffee at ko-fi.com"></a>
