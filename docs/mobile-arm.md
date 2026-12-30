# 移动端内存、位图与小游戏退出验收

## 回归范围

三个工作目录并排放置，均使用 `feat/texture-evict`。开发版保留 24 帧游戏时钟。对照的两倍目标指相同工作量耗时减半。需要在同一台手机上、同一路线下重新检验整场游戏的耗时和内存。

私有引擎的 `sync/ruffle-20261228` 保存 Ruffle 上游 `e21bbfc32`。三个仓库的 `feat/ruffle-08-mobile` 分支用于验证这次迁移，详见[官服实测](mobile-official.md)。目前运行版本基于 `304a3c9`，移入上游 `09e5e1b45` 的防递归卸载、`35b7241e8` 的卸载事件和 `1701fb5ba` 的逐行位图操作。完整迁移还涉及影片所有权、图形后端及本地 Metal 补丁。不要只改依赖版本号。

### 退出小游戏和中文缺字

官服默认采用引擎 `b758e55bd` 的移除重入保护。在 `flags.txt` 里写
`MOLE_REMOVE_REENTRANT=0` 重启即可回退。此保护避免脚本在接收移除事件时
对同一对象再次派发移除事件，并让批量移除的监听器看到前一项已经离场。
对照测试给重入次数设有上限，无需实际触发栈溢出。

在引擎仓根目录使用已配好 JDK 的终端执行以下测试。

```sh
MOLE_REMOVE_REENTRANT=1 cargo test --locked -j2 -p tests --test tests -- --include-ignored avm2/displayobjectcontainer_remove --test-threads=1
MOLE_REMOVE_REENTRANT=0 cargo test --locked -j2 -p tests --test tests -- --include-ignored avm2/displayobjectcontainer_remove --test-threads=1
```

开启时 7 项通过，关闭时 5 项通过、2 项失败。旧路径可见重复的
`removed #2`、`removedFromStage #2` 和批量移除顺序错误。
没有 Windows 现场转储，不能据此认定问题 #2 的闪退已解决。

- [问题 #2](https://github.com/moleworld-dev/MoleRuffle/issues/2) 所列首帧异常可用本机官方服缓存的影片离线复现。子时间轴还没有挂到显示树时，`loaderInfo` 为空，首帧访问 `sharedEvents` 时报 `Error #1009`。官方服现在按所属影片回退，存在显示树根时仍优先使用根。没有开启整组应用域和跳帧改动。自制测试使用非根符号，改成根符号会漏报。
- 另一个用例验证 `Loader.unloadAndStop` 调用子类覆盖的 `unload` 时可能无限递归。测试限制了递归层数，旧版计到 7 次，卸载事件 0 次，残留 1 个子对象。修复后依次为 1、1、0。Windows 主程序还沿用上游的 4,000,000 字节栈预留。原报告没有闪退调用栈，仍需复验。
- 使用 Ruffle 的实际字形解析器检查地图、拉姆和好友提示用字。纯拉丁设备字体会回退到中文字体。不能据此推断所有文本框的宽度、断行、按钮布局都正确。

### 本地运行

在主仓运行以下命令。末尾的反向对照应失败，字体反向对照需要安装 Times New Roman。测试影片仅包含自制脚本和图形。需要重新编译时，先构建桌面版，再运行 `python3 desktop/tests/scene/build.py`。

```sh
cargo test --locked -j 4 -p moleruffle-core -p moleruffle-desktop --lib --test device_text --test mobile_player --test scene_cycle
MOLE_AVM_FIXES=0 MOLE_DETACHED_LOADER_INFO=0 cargo test --locked -j 4 -p moleruffle-desktop --test mobile_player detached_first_frame
MOLE_LOADER_UNLOAD=0 cargo test --locked -j 4 -p moleruffle-desktop --test mobile_player return_map
MOLE_CJK_DEVICE_FONTS=0 cargo test --locked -j 4 -p moleruffle-core -p moleruffle-desktop --test device_text
MOLE_SCENE_GC=0 cargo test --locked -j 4 -p moleruffle-desktop --test scene_cycle
```

在 macOS 上将测试输出中 `Running tests/mobile_player.rs` 后的可执行文件路径赋给 `EXE`，用同一个程序交错执行 7 轮。第二行把两组都设为关闭，检查器必须报告未达标。不要同时运行其他压力测试。

```sh
python3 desktop/tests/check_mobile.py "$EXE"
python3 desktop/tests/check_mobile.py "$EXE" --negative-control
```

### ARM Mac 离线测量

下表为 7 轮中位数，采用空渲染后端，依赖使用优化等级 3。复制和混合各 40 帧，区域为 959 × 559。总耗时含启动和收尾。位图分配测试每帧新建 1024 × 512 个像素，连续 96 帧，定期克隆并销毁，保留首张至结束。测量期间不强制回收，结束后另验一次全部释放。

| 项目 | 关闭 | 开启 |
| --- | ---: | ---: |
| 位图分配测试进程峰值 | 223.2 MiB | 78.8 MiB |
| 位图分配测试帧耗时第 95 百分位 | 258 微秒 | 344 微秒 |
| 局部复制每帧中位耗时 | 547 微秒 | 52 微秒 |
| 透明混合每帧中位耗时 | 1,546 微秒 | 754 微秒 |
| 复制混合测试总耗时 | 86.319 毫秒 | 34.179 毫秒 |

增量回收依据动态位图像素容量增加工作量，每次更新额外计费不超过 128 KiB，主动销毁和回收会销账。这项策略降低了峰值，同时增加了压力测试的部分帧耗时。该分位数包含分配、脚本和回收，不是单独的垃圾回收停顿。内存统计只覆盖 AVM2 构造和克隆的像素，仍要核对系统内存和显存。

### 安卓模拟器同包对照

采用安卓壳 `b5d6b4b`、主仓 `dced708`、引擎 `a28541418`。ARM64 模拟器使用 API 34、两核、SwiftShader Vulkan 和 1280 × 720 画面，系统报告 2478 MiB 内存。官方服开始页使用热缓存。两次都启用 96 MiB 双池预算，只改变 `MOLE_BLEND_DEFER` 和 `MOLE_BLEND_BOUNDS`，先全关再全开。两次截图均出现完整开始按钮及背景。

| 观测项 | 关闭两项 | 开启两项 |
| --- | ---: | ---: |
| 屏幕呈现帧率 | 5.46 帧/秒 | 17.98 帧/秒 |
| 呈现间隔第 95 百分位 | 286.8 毫秒 | 81.8 毫秒 |
| 两池闲置纹理估算 | 193.36 MiB | 27.18 MiB |
| 进程 PSS 单次读数 | 332.85 MiB | 338.34 MiB |

每次冷启动后等到两条间隔 10 秒的日志均显示 12 个库。通过 `adb shell dumpsys SurfaceFlinger --list` 找到应用的 SurfaceView 图层，连续 6 次每隔 4 秒采集该层的 `--latency`。将第二列有效呈现时间去重排序，排除 0 和未完成标记，截取末尾 20 秒。分别得到 110 帧和 360 帧。用帧间隔数量除以首末帧的时间差，计算帧率。修改开关后需完整重启应用。安卓仓 `d38186a` 中的 `tools/present.py` 可复算这两份时间记录。真机采集时改为每秒读取一次，检测记录断档及停止出帧。

该轮呈现帧率为原来的 3.29 倍，尚未达到 24 帧。此处只有一组软件渲染对照，不能推算真机帧率。纹理估算降低了 85.9%，进程 PSS 单点读数略升。GPU 资源估算和操作系统驻留内存应分开记录。

两个池共用软预算，每帧保留同时使用过的纹理，避免反复重建。4 GiB 及以下或总量未知时为 96 MiB，6 GiB 及以下为 128 MiB，更高为 288 MiB。只改预算而不改混合图层时，开始页仍有相当于 55 张全屏纹理的闲置量。独立图层延后到合成前才分配，合成后归还，并按可见范围裁剪。Mac Metal 的双池回归中，8 MiB 预算下闲置量由 26 MiB 降至 8 MiB，连续 8 帧的热门尺寸未重复创建。

### 启动与恢复

- 有两份压缩影片长度正确、校验和错误。旧包在重启后仍然解压失败，报 `RES_BG` 未定义。保留原数据覆盖安装后，新包跳过这两份缓存并从官方服重新下载，恢复开始页。读回磁盘，两份长度均未变，解压和长度校验均通过。两个回归用例在修复前失败，修复后通过，另核对了 104 份正常压缩影片。损坏起因未确定。
- iPhone Duo 模拟器运行 iOS 27.1。去除重复浮层布局并统一字体排版密度后，冷启动前 30 秒内的 `pixels_per_point` 警告由 56 条降为 0 条。同一进程连续恢复 3 次，运行 `python3 ios/check-scene.py 日志路径` 验证激活后继续出帧。测试只覆盖活动屏和前后台，未检验折叠展开，模拟器内存取自主机。

### 回退开关

下列开关可设为 0 后重启。各项独立，修改一项时保持其它项不变。

| 开关 | 作用 |
| --- | --- |
| `MOLE_SCENE_GC` | 允许无外部引用的独立子域场景库释放 |
| `MOLE_BITMAP_GC` | 按动态像素分配推动增量回收，移动端默认开 |
| `MOLE_BITMAP_ROWS` | 不同位图间按行复制或混合 |
| `MOLE_BLEND_DEFER` | 独立混合图层在合成前才绘制 |
| `MOLE_BLEND_BOUNDS` | 按混合图层的实际范围绘制 |
| `MOLE_MOBILE_POOL` | 两个纹理池共享预算，关闭时 iOS 使用旧的 288 MiB 单池预算，安卓恢复定期清池 |
| `MOLE_DETACHED_LOADER_INFO` | 官方服未挂载的子时间轴使用所属影片的加载信息。2016 版原有的兼容选项独立保留 |
| `MOLE_LOADER_UNLOAD` | 直接卸载并在内容移除前通知监听器 |
| `MOLE_CJK_DEVICE_FONTS` | 纯拉丁字体请求优先匹配中文字体 |

## 真机对照路线

使用开发签名覆盖的 iPhone 和一部 3 至 4 GiB 内存的安卓 ARM64 手机。每台固定画质、分辨率比例和网络，按同一路线各跑一轮旧包和新包。不要清理现有账号或存档。

1. 官方服登录后在同一地图停留 2 分钟，记录起点。查看地图区域信息、拉姆物品分类和好友请求文字。
2. 往返三个固定场景，至少切换 15 次。进入并正常退出同一个小游戏 5 次，等结算完成再返回地图，检查背景和点击。连续打开、关闭兑换弹窗 10 次。
3. 切后台 3 秒再恢复，重复 3 次。折叠屏展开和折回各 5 次，检查点击位置、键盘和手柄。总计至少 30 分钟，最后回到起点静置 3 分钟。
4. 记录首次异常的时间、地点和动作。iOS 取“文件”中 MoleRuffle 的 `logs`。安卓保存 `adb logcat -s ruffle`，每分钟采一次 `adb shell dumpsys meminfo rs.ruffle`。对齐相同场景的内存、位图、库数量、帧时和异常，重点核对最后 3 分钟是否回落。分享前去掉账号和网络会话信息。
