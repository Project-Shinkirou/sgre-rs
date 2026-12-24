# Windows 本地接入

本仓库基于 AlpaGit/sgre-rs 的 bdf1bf4206e6d847f25f4cfd6a900171f488c39d。核心入口位于 crates/shinki，依赖 CoreKit 的 ABI v4。Manager 需要能识别 kaleido 引擎家族。此版本只验证 Steam 版 SGRe，不会把其他带 PSB 文件的游戏自动当作 SGRe。测试机使用 Steam Build 25953359，简体中文。

## 使用

1. 使用带有 Kaleido ADV Workshop 识别规则的 Windows x64 Manager。从本地导入 target/kaleido-windows-x86_64.zip，选择含原始 EXE 和 wind3d11data 的安装根目录。Windows 上需让 Manager 进程在 PATH 中找到 FFmpeg。
2. 核心默认简中。可选择 schinese、tchinese、en、ja。建议为每个安装指定独立绝对路径 save_root。默认保存到 %LOCALAPPDATA%/sgre-rs/shinki-kaleido/sgre。不要选用 Steam 原版存档目录。既有系统设置可能覆盖初始语言。
3. Enter 确认，方向键选择，Esc 返回。正文中按数字 1 或 F9 打开系统菜单，选择 SAVE 和槽位。重新启动后在 CONTINUE 中选 LOAD，选择已存槽位，再向左选“是的”确认。F8 对应快速保存。鼠标移动和按下应按顺序传递。
4. Release 桌面程序 sgre-app.exe 是独立运行时，使用自己的目录和音频前端。核心 ZIP 不含商业资源、游戏本体或 FFmpeg。

## 构建与验证

在 Windows Git Bash 环境执行下列命令。打包脚本需要 Python 3.11 或更新版本。

~~~sh
./x.sh build --locked --release -p shinki-kaleido -p sgre-app --lib --bins
python crates/shinki/pack.py
./x.sh test --locked -p m2-host --lib
./x.sh test --locked -p m2-squirrel --test integration vm_tests
~~~

所有无头验收都应显式指定时钟驱动的空音频后端。下方命令会在单独目录复制游戏并隔离存档，要求有足够的临时空间。短测试只能验证引擎选择及启动。不同运行速度下按键的时间点需要根据画面确认。

~~~sh
shinki-emu-manager headless --core target/kaleido-windows-x86_64.zip --game-dir "$SGRE_DIR" --audio-device nullaudiodevice --frames 600 --capture-frame 350 --output artifacts/boot
~~~

## 存档与画面

新存档按系统本地时间记录日期。缩略图取自游戏请求的剧情屏幕，保存在槽位原有的 RGB 数据区。旧档如果没有图像或使用固定日期，读档时保留原样。需要更新时，可在游戏里另存到新槽位。没有自动改写旧存档。

立绘按 M2 的 RGBA 顺序和 RGB 中性值 128 混合。菜单的焦点切换动画使用独立于父级面板的计时。TIPS 从游戏脚本提供的对话框库取得基类，并保持零售版调试开关关闭。

## 当前边界

脚本析构按帧在调度边界执行，依赖弱引用打破回调环，未实现通用循环垃圾回收。动态语句支持面板工厂使用的计数循环。尚未覆盖完整路线、所有角色与菜单、云同步或原版存档互通。该核心的桌面验证目标为 Windows x64。无头结果不能证明实体音频设备兼容。
