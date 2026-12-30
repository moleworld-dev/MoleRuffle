//! MoleRuffle 跨平台共享核心
//!
//! 这里集中放“与平台无关、五端(Win/macOS/Linux/Android/iOS)共用”的东西:
//!   - 摩尔庄园网页版的固定配置(SWF 入口、base、舞台尺寸、标题)
//!   - 把一个 `PlayerBuilder` 配成“摩尔庄园专用”的设置(关键:域名守卫 spoof)
//!   - 一个对游戏放行 socket 的 `NavigatorInterface` 实现
//!   - 中文字体回退链(让动态文本也能显示中文)
//!
//! 各平台壳层(desktop / android / ios)只负责提供平台后端
//! (window/render/audio/future-spawner),其余统一调用这里。

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ruffle_core::backend::ui::{
    DialogResultFuture, FileFilter, FontDefinition, FullscreenError, MouseCursor,
    MultiDialogResultFuture, UiBackend,
};
use ruffle_core::config::Letterbox;
use ruffle_core::font::{DefaultFont, FontFileData, FontQuery};
use ruffle_core::{LoadBehavior, Player, PlayerBuilder, StageScaleMode};
use ruffle_frontend_utils::backends::navigator::NavigatorInterface;
use ruffle_frontend_utils::backends::storage::DiskStorageBackend;
use ruffle_render::quality::StageQuality;
use unic_langid::LanguageIdentifier;
use url::Url;

pub mod cache;
mod icon_log;
pub use icon_log::game_log;
pub use cache::{CachingNavigator, PENDING_BIG_LOAD_TRIM, cache_dir};
pub mod mem;
pub mod session;
pub mod overlay;
mod root_retry;
pub use root_retry::RootMovieRetry;
pub mod server;
pub mod settings;
pub mod workers;
pub mod ws_proxy;
pub use server::{ServerConfig, base_url as game_base_url, swf_url as game_swf_url};

/// 固定舞台尺寸(Client.swf 的逻辑尺寸)。
pub const STAGE_WIDTH: u32 = 960;
pub const STAGE_HEIGHT: u32 = 560;

/// 窗口标题。非官方服会带上服务器名,避免玩家分不清自己连的是哪个服。
pub fn window_title() -> String {
    let s = server::selected();
    // 电脑上设置界面的入口是快捷键,标题里提示一下。
    let hint = if cfg!(target_os = "macos") { "  ·  ⌘, 设置" } else { "  ·  F10 设置" };
    if s.id == server::OFFICIAL.id {
        format!("摩尔庄园 · MoleRuffle{hint}")
    } else {
        format!("摩尔庄园 · MoleRuffle（{}）{hint}", s.name)
    }
}

/// 本客户端的默认画质(决定 MSAA 采样数)。`apply_mole_settings` 用它配播放器,平台壳用它
/// 让渲染后端提前在后台编好对应采样数的管线。
///
/// iOS 真机关 MSAA(Low=1x)。Apple GPU 最大 4x MSAA,High8x8 在真机被钳到 4x、
/// 仍要按全屏物理像素(~2868×1320)分配 ~90MB+ MSAA framebuffer,且乘进每个滤镜/cacheAsBitmap
/// 离屏目标 → 进游戏世界叠纹理超 iOS jetsam 内存上限被 SIGKILL(实测真机闪退)。关 MSAA + 壳层
/// render_scale 降采样后显存大降。摩尔庄园源美术仅 960×560,关 MSAA 视觉几乎无感。桌面窗口小,
/// 保留 High8x8 高画质。
/// 实验开关:MOLE_QUALITY=low|medium|high|high8x8 运行时选画质/MSAA(测 MSAA 对高帧率 GPU 成本)。
/// 未设=各端默认。采样数:low=1x medium=2x high=4x high8x8=8x(Metal 钳 4x)。
pub fn default_stage_quality() -> StageQuality {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    let default_quality = StageQuality::Low;
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    let default_quality = StageQuality::High8x8;
    match std::env::var("MOLE_QUALITY").as_deref() {
        Ok("low") => StageQuality::Low,
        Ok("medium") => StageQuality::Medium,
        Ok("high") => StageQuality::High,
        Ok("high8x8") => StageQuality::High8x8,
        _ => default_quality,
    }
}

/// 进程级环境初始化:先读开关文件,再给各项开关设默认值(已经设了的不覆盖)。
///
/// ★必须在进程里还只有一个线程时调用★(桌面和 iOS 壳 `desktop_main` 的第一行):
/// `set_var` 与其它线程同时读环境变量(C 的 getenv)是未定义行为,而一进入事件循环,
/// tokio 运行时、缓存清理线程、音频线程、Metal 线程都已经在跑。多次调用只有第一次生效。
///
/// 开关文件 `flags.txt`(每行 `KEY=0` 或 `KEY=1`,`#` 开头为注释;只认 `FLAG_KEYS` 里的回退开关):
///   - iOS:App 的"文稿"目录(Info.plist 打开了文件共享,用户能在"文件"App →"我的 iPhone"→
///     MoleRuffle 里放进去),其次 `<数据目录>/MoleRuffle/flags.txt`;
///   - 桌面:`<数据目录>/MoleRuffle/flags.txt`(mac 为 ~/Library/Application Support/MoleRuffle)。
/// 移动端设不了环境变量,这是现场关掉某项新功能(例如 `MOLE_DIRTY_RECT=0`、`MOLE_METAL_SINGLE_CB=0`)
/// 的唯一办法。真正的环境变量优先于文件。
pub fn init_process_env() {
    init_process_env_with(set_default);
}

/// 安卓由系统启动虚拟机，不能假定整个进程只有 Rust 主线程。
/// 壳层在启动游戏线程前传入系统的环境变量设置接口，禁止覆盖已有值。
pub fn init_process_env_with(set_default: impl Fn(&str, &str)) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        load_flags_file(&set_default);
        // 游戏内设置界面保存的设置(settings.txt):作为环境变量默认值,开关文件与手动设的环境变量优先。
        let applied = settings::apply_at_startup(&set_default);
        if !applied.is_empty() {
            FLAGS_APPLIED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(format!("(设置文件){}", applied.join(" ")));
        }
        // ★家园/场景灰屏根治(#1010 族,ABC-A1):被加载 SWF(如家园默认背景 160030.swf)主时间轴
        // 第1帧的嵌套多帧 MovieClip(mc2/door_mc)与命名按钮 btn,在 Ruffle 单趟 construct_frame 里
        // 不被构造 → 游戏加载回调访问 goodsMC.mc2.getChildAt(0) / owner.parent["btn"] 拿到 undefined
        // → #1010/#1009 → 家园背景初始化夭折灰屏。启用 fork 里已实现的 eager-construct 递归补齐
        // (loader.rs:2112 门控 + :2421 递归):只【补上】Flash 派发 complete 前本就会做的构造,从不
        // 删改重排(loader.rs:2101-2104),且只对调用本函数的摩尔庄园路径生效(摩尔勇士 hero.61.com
        // 不调此函数,拿逐字节上游行为,隔离成立)。live 读 env,启动期设置立即生效。
        set_default("MOLE_LOADER_EAGER_CONSTRUCT", "1");
        // 官服移除监听器可能再次移除同一对象，按 Flash 语义抛出可捕获的 #2094。
        if server::selected().id == server::OFFICIAL.id {
            set_default("MOLE_REMOVE_REENTRANT", "1");
        }
        // 2016 联机版的客户端需要 fork 里与 Flash 对齐的三处 AVM2 修复(见 server.rs);引擎只读一次。
        if server::selected().avm_fixes {
            set_default("MOLE_AVM_FIXES", "1");
        }
        // 影片背景色生效前用黑色清屏(fork 默认白色):iOS 启动屏是黑的,等 Client.swf 那几秒
        // 整屏闪白很刺眼。影片自己的背景色一旦生效照常使用。见 ruffle-fork player.rs。
        set_default("MOLE_DEFAULT_BG_BLACK", "1");
        // ★Metal 单命令缓冲(vendor/wgpu-core 补丁,见根 Cargo.toml 的 [patch.crates-io])★:
        // 官方 wgpu-core 给每个渲染通道开 2 个 MTLCommandBuffer(其中 "Pre Pass" 在 Metal 上恒为空),
        // 通道之间的每段上传拷贝再开 1 个。摩尔庄园一帧几十个通道(每个发光滤镜 2×quality+1 个),
        // 命令缓冲的创建/提交占了渲染主线程的一多半。补丁让通道续写进同一个命令缓冲,渲染命令与顺序不变。
        // 实测桌面登录页 render() 6.4ms → 2.7ms(desktop/perf-ab.sh 交替三轮)。只对 Metal 生效,其它后端
        // 走原路径;紧急回退:启动前设 MOLE_METAL_SINGLE_CB=0。开关在第一个渲染通道时读取一次,必须早于首帧。
        set_default("MOLE_METAL_SINGLE_CB", "1");
        // 记录每个 SWF 加载进哪个应用程序域(排查切场景内存不回落:进了调用方自己的域,脚本类
        // 会一直引用着场景影片,影片库就不可能随场景释放)。
        set_default("MOLE_LOG_LOAD_DOMAIN", "1");
        #[cfg(any(target_os = "ios", target_os = "android"))]
        set_default("MOLE_LETTERBOX_FORCED_ALIGN", "1");
        // 位图后台预解码(fork 快路径):解好未取的像素暂存在内存里,手机内存紧,预算减半(桌面 64MB)。
        #[cfg(any(target_os = "ios", target_os = "android"))]
        set_default("MOLE_PREDECODE_MB", "32");
        // 排队只保留位图弱引用，工作线程解码时共享只读压缩数据。
        #[cfg(any(target_os = "ios", target_os = "android"))]
        set_default("MOLE_SHARED_PREDECODE", "1");
        // 缓存工作线程已展开的影片直接交给解析器，避免主线程再分配整份数据。
        #[cfg(any(target_os = "ios", target_os = "android"))]
        set_default("MOLE_OWNED_FWS", "1");
        // 限制离屏读回缓冲，逐帧释放长时间未复用的纹理尺寸。
        #[cfg(any(target_os = "ios", target_os = "android"))]
        set_default("MOLE_COLD_POOL", "1");
        // 空 LoaderInfo 查询不创建资源库，独立图片库随其应用域回收。
        set_default("MOLE_IMAGE_LIBRARY_GC", "1");
        // 官服地图弹窗反复定义数百个矢量形状，移动端只在首次绘制时拼接路径。
        #[cfg(any(target_os = "ios", target_os = "android"))]
        if server::selected().id == server::OFFICIAL.id {
            set_default("MOLE_VECTOR_STATE", "1");
            // 多重采样下按横带绘制密集小特效，关闭后优先归还连续闲置的大纹理。
            set_default("MOLE_DENSE_TILES", "1");
            set_default("MOLE_BIG_POOL_TRIM", "1");
            // 官服带版本串的小地图复用已展开字节，整个导航器最多保留 3 MiB。
            #[cfg(target_os = "ios")]
            set_default("MOLE_MAP_HOT", "1");
            // 仅在独立影片库实际析构后扫描弱索引。
            set_default("MOLE_SCENE_PRUNE", "1");
            // 保持嵌套跳帧次序，省掉已构造叶节点的重复构造检查。
            set_default("MOLE_FAST_CONSTRUCT", "1");
            // 只跳过没有子级、待执行脚本或排队跳转的叶节点。
            set_default("MOLE_FAST_SCRIPTS", "1");
            // 仅在启用移动端提前回收的播放器中生效。高压时增加每次回收步数。
            set_default("MOLE_GC_SLICE", "1");
            // 仅在低内存分片回收且已清掉旧预览键时追加有限的收集工作。
            set_default("MOLE_BAG_GC", "1");
        }
        // 官服重复进图时避免重建完全相同的纯矢量网格。其他宿主保留显式选择。
        #[cfg(target_os = "ios")]
        if server::selected().id == server::OFFICIAL.id {
            set_default("MOLE_REVISIT_MESH", "1");
            set_default("MOLE_LAYERED_MESH", "1");
        }
    });
}

/// 环境变量没设时才设(开关文件和外部环境变量优先)。只在 `init_process_env` 里调用。
fn set_default(key: &str, value: &str) {
    if std::env::var_os(key).is_none() {
        // SAFETY: 只在 init_process_env 里调用,调用方保证此时进程只有一个线程。
        unsafe { std::env::set_var(key, value) };
    }
}

/// 读 `flags.txt`(见 `init_process_env`)。
fn load_flags_file(set_default: impl Fn(&str, &str)) {
    // iOS:App 的"文稿"目录(Info.plist 开了文件共享,用户能在"文件"App 里放文件)。
    // 桌面:只读 <数据目录>/MoleRuffle/flags.txt —— 不读 ~/Documents(会弹隐私授权,也可能误读同名文件)。
    #[cfg(target_os = "ios")]
    let candidates = [
        dirs::document_dir().map(|d| d.join("flags.txt")),
        dirs::data_local_dir().map(|d| d.join("MoleRuffle").join("flags.txt")),
    ];
    #[cfg(not(target_os = "ios"))]
    let candidates = [dirs::data_local_dir().map(|d| d.join("MoleRuffle").join("flags.txt"))];
    for path in candidates.into_iter().flatten() {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let (mut applied, mut ignored) = (Vec::new(), Vec::new());
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                ignored.push(line.to_string());
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            // 只放行这些回退开关,取值只认 0/1:这个文件是给"现场关掉某项新功能"用的,不能变成
            // 改任意环境变量的入口(例如 MOLE_FPS 会让帧基游戏整体加速)。
            if !FLAG_KEYS.contains(&key) || !matches!(value, "0" | "1") {
                ignored.push(format!("{key}={value}"));
                continue;
            }
            if std::env::var_os(key).is_none() {
                set_default(key, value);
                applied.push(format!("{key}={value}"));
            }
        }
        // 日志系统此时可能还没初始化,先放进全局,初始化后由壳层打印。
        let mut note = format!("{}: 生效 [{}]", path.display(), applied.join(" "));
        if !ignored.is_empty() {
            note.push_str(&format!(
                " 忽略 [{}](只认下列开关且取值为 0/1:{})",
                ignored.join(" "),
                FLAG_KEYS.join(" ")
            ));
        }
        FLAGS_APPLIED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(note);
    }
}

/// flags.txt 允许设置的开关(都是新功能的回退开关,取值 0/1)。
const FLAG_KEYS: &[&str] = &[
    "MOLE_CJK_DEVICE_FONTS",
    "MOLE_DETACHED_LOADER_INFO",
    "MOLE_REMOVE_REENTRANT",
    "MOLE_DEFER_GOTO",
    "MOLE_LOADER_UNLOAD",
    "MOLE_BITMAP_ROWS",
    "MOLE_MUTE",
    "MOLE_DISCONNECT_UI",
    "MOLE_MOBILE_POOL",
    "MOLE_PRESSURE_CACHE",
    "MOLE_SCENE_PRUNE",
    "MOLE_ANDROID_FRAME_PACING",
    "MOLE_ANDROID_SPLIT_BACKENDS",
    "MOLE_COLD_POOL",
    "MOLE_MOBILE_GC",
    "MOLE_GC_SLICE",
    "MOLE_OWNED_FWS",
    "MOLE_GC_TIME_SLICE",
    "MOLE_GC_BATCH_SWEEP",
    "MOLE_GC_SHARE_TICK",
    "MOLE_DELAY_RESOLVE",
    "MOLE_STREAM_SLICE",
    "MOLE_RIGHT_RAIL",
    "MOLE_SWF_HUD",
    "MOLE_FULLSCREEN",
    "MOLE_WORLD_EDGES",
    "MOLE_MAP_HOT",
    "MOLE_SCENE_BACKDROP",
    "MOLE_GC_TIMING",
    "MOLE_IOS_AUTOFILL",
    "MOLE_IOS_HUD",
    "MOLE_PAD_OPEN",
    "MOLE_BITMAP_GC",
    "MOLE_CACHE_GC",
    "MOLE_SCENE_GC",
    "MOLE_IMAGE_LIBRARY_GC",
    "MOLE_SCENE_LIFETIME",
    "MOLE_PANEL_LIFETIME",
    "MOLE_BAG_ATTACH",
    "MOLE_BAG_GC",
    "MOLE_TASK_LIFETIME",
    "MOLE_TAIL_LIFETIME",
    "MOLE_TAIL_RECHECK",
    "MOLE_SHARE_LIBRARY_BITMAPS",
    "MOLE_IDLE_MESH_GC",
    "MOLE_IDLE_CAB",
    "MOLE_DIRTY_RECT",
    "MOLE_INTERP_BUDGET",
    "MOLE_CAB_MEMO",
    "MOLE_BLEND_DEFER",
    "MOLE_CAB_BLIT",
    "MOLE_XFORM_64K",
    "MOLE_LAZY_SHAPE",
    "MOLE_VECTOR_STATE",
    "MOLE_FAST_CONSTRUCT",
    "MOLE_FAST_SCRIPTS",
    "MOLE_REVISIT_MESH",
    "MOLE_LAYERED_MESH",
    "MOLE_BITMAP_PREDECODE",
    "MOLE_SHARED_PREDECODE",
    "MOLE_BLEND_BOUNDS",
    "MOLE_BLEND_TILES",
    "MOLE_DENSE_TILES",
    "MOLE_BIG_POOL_TRIM",
    "MOLE_BLEND_TILE_MEMO",
    "MOLE_EMPTY_REUSE",
    "MOLE_DT_CLAMP",
    "MOLE_METAL_SINGLE_CB",
    "MOLE_METAL_TRIPLE",
    "MOLE_PREWARM",
    "MOLE_PREFETCH",
    "MOLE_CACHE_TEXT",
    "MOLE_FAST_PATHS",
];

/// 开关文件里实际生效的项(供壳层在日志初始化后打印)。
pub static FLAGS_APPLIED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// 把一个全新的 `PlayerBuilder` 配成“摩尔庄园专用”。
///
/// 这是五端共享的关键装配:平台壳层先 `with_renderer/with_audio/with_navigator`,
/// 再调本函数补齐摩尔庄园需要的设置(尤其是 spoof,缺了它进不去游戏)。
pub fn apply_mole_settings(builder: PlayerBuilder) -> PlayerBuilder {
    // 进程级环境变量(各项开关的默认值、开关文件)。正常情况下平台壳已在进程最开头调过,这里是兜底。
    init_process_env();

    // 画质/MSAA:见 default_stage_quality(iOS 1x,桌面 High8x8)。
    let quality = default_stage_quality();
    // ★舞台贴顶(仅移动端)★:折叠屏展开 / iPad 这类比舞台 960:560 更"方"的屏幕上,
    //   ShowAll 默认把游戏垂直居中,上下各留一条窄黑边,虚拟手柄只能压在游戏上。贴顶后
    //   两条窄边合成底部一整条,手柄放进去完全不挡画面(见 desktop/src/pad_layout.rs)。
    //   普通手机横屏比舞台更宽,垂直方向没有余量(build_matrices 里 height_delta=0),
    //   贴顶与居中结果完全一样,所以对普通手机零影响;且对齐只含 TOP,水平仍居中。
    //   强制(force)防止 SWF 自己改 stage.align 把它挪回去。桌面窗口没有手柄,保持居中。
    //   ★配套★:上游只在对齐为空时画黑边,强制贴顶会让黑边消失、两侧露出白色舞台背景和舞台外
    //   内容(实测 iPhone 两侧白边)。MOLE_LETTERBOX_FORCED_ALIGN 让 fork 在宿主强制对齐时照样画黑边。
    //   (MOLE_LETTERBOX_FORCED_ALIGN 在 init_process_env 里设置。)
    #[cfg(any(target_os = "ios", target_os = "android"))]
    let builder = builder.with_align(ruffle_core::StageAlign::TOP, true);

    // 只允许独立子域的场景库随最后一个使用者回收。引擎对其他宿主默认关。
    // 官方服小游戏的独立子时间轴会在挂到舞台前用 loaderInfo.sharedEvents 通知宿主。
    // 单独开放此项，不改变应用域查找顺序和跳帧规则。
    let detached_info = match std::env::var("MOLE_DETACHED_LOADER_INFO").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => server::selected().id == server::OFFICIAL.id,
    };
    let official = server::selected().id == server::OFFICIAL.id;
    let scene_gc = std::env::var("MOLE_SCENE_GC").as_deref() != Ok("0");
    let scene_lifetime = scene_gc && official
        && std::env::var("MOLE_SCENE_LIFETIME").as_deref() != Ok("0");
    let panel_lifetime = std::env::var("MOLE_PANEL_LIFETIME").as_deref() != Ok("0");
    #[cfg(any(target_os = "ios", target_os = "android"))]
    let mobile_gc = official
        && use_mobile_gc(
            mem::total_ram_mb(),
            std::env::var("MOLE_MOBILE_GC").ok().as_deref(),
            cfg!(target_os = "ios")
                && scene_lifetime
                && panel_lifetime
                && std::env::var("MOLE_BAG_ATTACH").as_deref() != Ok("0")
                && std::env::var("MOLE_GC_SLICE").as_deref() == Ok("1")
                && std::env::var("MOLE_BAG_GC").as_deref() == Ok("1"),
        );
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    let mobile_gc = false;
    // 只清理脱离显示树的绘制目标，保留脚本对象和同帧重挂的控件。
    let detached_cache_gc = match std::env::var("MOLE_IDLE_CAB").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => cfg!(any(target_os = "ios", target_os = "android")),
    };
    let idle_mesh_gc = match std::env::var("MOLE_IDLE_MESH_GC").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => cfg!(any(target_os = "ios", target_os = "android")),
    };
    let share_bitmaps = match std::env::var("MOLE_SHARE_LIBRARY_BITMAPS").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => cfg!(any(target_os = "ios", target_os = "android")),
    };
    let cache_gc = match std::env::var("MOLE_CACHE_GC").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => cfg!(target_os = "ios"),
    };
    let bitmap_gc = match std::env::var("MOLE_BITMAP_GC").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => cfg!(any(target_os = "ios", target_os = "android")),
    };
    tracing::info!("缓存纹理增量回收 {cache_gc}，独立场景库回收 {scene_gc}，移动端提早回收 {mobile_gc}，动态位图增量回收 {bitmap_gc}，共享库位图 {share_bitmaps}，闲置网格回收 {idle_mesh_gc}");
    builder
        .with_scene_library_gc(scene_gc)
        .with_mobile_gc_pacing(mobile_gc)
        .with_mole_scene_lifetime(scene_lifetime)
        .with_mole_panel_lifetime(panel_lifetime)
        .with_mole_tail_lifetime(std::env::var("MOLE_TAIL_LIFETIME").as_deref() != Ok("0"))
        .with_mole_task_lifetime(std::env::var("MOLE_TASK_LIFETIME").as_deref() != Ok("0"))
        .with_shared_library_bitmaps(share_bitmaps)
        .with_idle_mesh_gc(idle_mesh_gc)
        .with_detached_cache_gc(detached_cache_gc)
        .with_deferred_script_goto(
            server::selected().id == server::OFFICIAL.id
                && std::env::var("MOLE_DEFER_GOTO").as_deref() != Ok("0"),
        )
        .with_detached_loader_info(detached_info)
        .with_bitmap_rows(std::env::var("MOLE_BITMAP_ROWS").as_deref() != Ok("0"))
        .with_cache_gc(cache_gc)
        .with_bitmap_gc(bitmap_gc)
        .with_loader_unload_events(std::env::var("MOLE_LOADER_UNLOAD").as_deref() != Ok("0"))
        .with_autoplay(true)
        .with_letterbox(Letterbox::On)
        .with_quality(quality)
        // ★ 强制 ShowAll:摩尔庄园舞台固定 960x560 且用 NoScale(老 Flash 游戏惯例),
        //   在手机/缩放窗口上会溢出屏幕。强制 ShowAll(force=true)把整个舞台等比缩放
        //   letterbox 适配任意屏幕尺寸,无视 SWF 自设的 scaleMode。
        .with_scale_mode(StageScaleMode::ShowAll, true)
        // 边下边跑:数百个资源 SWF 是运行时陆续拉的
        .with_load_behavior(LoadBehavior::Streaming)
        // ★ 宿主伪装 spoof:让 Client.swf 以为自己就在官网上(playerType/ExternalInterface 判定),
        //   不要 navigateToURL 弹走。★必须跟着当前服务器变★——spoof 决定引擎眼里 root movie 的
        //   URL,而 SharedObject(.sol)落盘路径是 {movie_host}/{local_path}/{name}.sol,spoof 不
        //   跟着换 = 官方服与平行服的存档写进同一棵目录互相覆盖(登录框看到别服的米米号,静默污染)。
        //   跟着换则分服是引擎白送的,mole_storage_dir() 不用动。详见 server.rs 头注释。
        .with_spoofed_url(Some(server::selected().spoof_url.to_string()))
        .with_page_url(Some(server::selected().spoof_url.to_string()))
        // 伪装成较新的 Flash Player 版本(摩尔庄园按 plugin 版本判断兼容)
        .with_player_version(Some(32))
        // 实验开关:MOLE_FPS=60 强制覆盖 SWF 的 24fps(用来测摩尔庄园是"帧基"还是"时间基")。
        // 默认(未设/解析失败)= None → 用 SWF 自带 24fps,零影响。帧基游戏提帧率会整体加速,
        // 时间基则只变顺不变快。forced_frame_rate 由 with_frame_rate(Some) 自动置真、覆盖 SWF 头。
        .with_frame_rate(
            std::env::var("MOLE_FPS")
                .ok()
                .and_then(|s| s.parse::<f64>().ok()),
        )
}

/// 摩尔庄园本地存储(Flash `SharedObject` / `.sol`)的磁盘根目录。
///
/// 没有它,`PlayerBuilder` 默认装的是 `MemoryStorageBackend`(纯内存,见 ruffle
/// `core/src/player.rs:2975`),进程一退所有 `SharedObject` 全丢——登录页“记住账号”
/// 勾了也白勾,重启就没了。这里给出各端**可写、且重启/更新后仍保留**的目录:
///
///   - 桌面:`dirs::data_local_dir()`(mac=`~/Library/Application Support`,
///     win=`%LOCALAPPDATA%`,linux=`~/.local/share`)/MoleRuffle/SharedObjects
///   - iOS:`dirs::data_local_dir()` 在沙盒里就是 `$HOME/Library/Application Support`
///     ($HOME = app 容器根);Application Support 不对用户可见、不进 iCloud 文档,
///     是放 app 私有数据的标准位置,App 更新保留、仅卸载时清除(符合预期)。
///   - Android:`~/.local/share`(壳层若拿到 app filesDir 可改传绝对路径,见
///     [`attach_storage_at`])。
///
/// `DiskStorageBackend` 会在此目录下按 `{host}/{swf}/{name}.sol` 落盘
/// (摩尔庄园即 `mole.61.com/Client.swf/<名字>.sol`),目录不存在会自动创建。
pub fn mole_storage_dir() -> PathBuf {
    let base = dirs::data_local_dir().unwrap_or_else(|| {
        // 极少数环境拿不到标准数据目录时,退到 HOME(再退到当前目录),保证仍是磁盘持久化。
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
    });
    base.join("MoleRuffle").join("SharedObjects")
}

/// 给 `PlayerBuilder` 装上指向 `dir` 的磁盘存储后端([`DiskStorageBackend`])。
///
/// 平台壳如果能拿到更合适的可写目录(如 Android 的 app `filesDir`),
/// 直接传进来即可;否则用 [`attach_storage`] 走默认目录。
pub fn attach_storage_at(builder: PlayerBuilder, dir: PathBuf) -> PlayerBuilder {
    tracing::info!("SharedObject 存储目录: {}", dir.display());
    builder.with_storage(Box::new(DiskStorageBackend::new(dir)))
}

/// 给 `PlayerBuilder` 装上磁盘存储后端,目录用 [`mole_storage_dir`](各端默认数据目录)。
///
/// 五端壳层在 `apply_mole_settings` 之后(或之前皆可,`with_storage` 只是覆盖默认)
/// 调用一次,`SharedObject`(记住账号/各类本地存档)就会持久化到磁盘,重启不丢。
pub fn attach_storage(builder: PlayerBuilder) -> PlayerBuilder {
    attach_storage_at(builder, mole_storage_dir())
}

/// 加载游戏前统一应用音量和字体。静音保留混音与时间轴行为，不改变系统音量。
pub fn initialize_player(player: &mut Player) {
    apply_mute(player, std::env::var("MOLE_MUTE").ok().as_deref());
    set_mole_fonts(player);
}

fn apply_mute(player: &mut Player, flag: Option<&str>) {
    if flag == Some("1") {
        player.set_volume(0.0);
        tracing::info!("客户端全部音频已静音");
    }
}

/// 设置中文字体回退链。
///
/// 游戏大部分 UI 用内嵌字体(实测“摩尔城堡”等已能正常显示),
/// 但动态文本(玩家名/聊天/系统提示)走 `_sans`/`_serif` 设备字体,
/// 需要给出各平台可用的中文字体名,Ruffle 才能从系统字体库里找到回退。
///
/// 真正“一定有中文字体”的保险做法是各端自带一份中文 TTF 并注册为 device font,
/// 这里先给系统字体名的回退链(macOS=PingFang / Win=YaHei / Linux·Android=Noto CJK / iOS=PingFang)。
pub fn set_mole_fonts(player: &mut Player) {
    player.set_default_font(
        DefaultFont::Sans,
        vec![
            "PingFang SC".into(),      // macOS / iOS
            "Microsoft YaHei".into(),  // Windows
            "Noto Sans CJK SC".into(), // Linux / Android
            "Source Han Sans SC".into(),
            "Heiti SC".into(),
            "Arial".into(),
        ],
    );
    player.set_default_font(
        DefaultFont::Serif,
        vec![
            "Songti SC".into(),
            "SimSun".into(),
            "Noto Serif CJK SC".into(),
            "Times New Roman".into(),
        ],
    );
    player.set_default_font(
        DefaultFont::Typewriter,
        vec![
            "PingFang SC".into(),
            "Noto Sans CJK SC".into(),
            "Courier New".into(),
        ],
    );
}

/// 摩尔庄园专用的 `NavigatorInterface`。
///
/// - `confirm_socket`:一律放行(等价桌面版 `--tcp-connections allow`),
///   让游戏能裸 TCP 连 `123.206.131.236:1865` / `:3200` 等服务器。
/// - `navigate_to_website`:外链(充值页等),本基础实现先只记日志;
///   桌面壳可覆盖为打开系统浏览器。
/// - `open_file`:本地文件,这里直接走 std(本客户端基本不需要)。
#[derive(Clone, Default)]
pub struct MoleNavigatorInterface;

impl NavigatorInterface for MoleNavigatorInterface {
    fn navigate_to_website(&self, url: Url) {
        // 2016 联机版:账号相关链接改去本服账号中心(与网页版一致),其余照旧忽略。
        if let Some(account) = server::selected().account_url
            && url.host_str() == Some("account.61.com")
        {
            open_in_browser(account);
            return;
        }
        tracing::info!("navigate_to_website(忽略): {url}");
    }

    fn open_file(
        &self,
        path: &Path,
    ) -> impl std::future::Future<Output = io::Result<std::fs::File>> + Send {
        let path = path.to_path_buf();
        async move { std::fs::File::open(path) }
    }

    fn confirm_socket(
        &self,
        host: &str,
        port: u16,
    ) -> impl std::future::Future<Output = bool> + Send {
        tracing::info!("放行 socket: {host}:{port}");
        async move { true }
    }
}

/// 用系统浏览器打开网址(只用于内置的固定网址)。手机端暂时只记日志。
fn open_in_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let cmd = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let cmd = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
    let cmd = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(any(target_os = "ios", target_os = "android"))]
    let cmd: std::io::Result<()> = Err(std::io::Error::other("手机端还没接系统浏览器"));
    match cmd {
        Ok(_) => tracing::info!("已在浏览器打开 {url}"),
        Err(e) => tracing::warn!("打不开浏览器({e}),请手动访问 {url}"),
    }
}

/// 已知**只含拉丁字形、无中文**的系统字体名。摩尔庄园里由 `new TextField()` +
/// `new TextFormat()`(未设 `.font`)动态创建的文本(如世界地图弹窗里各地图的
/// 任务/游戏/购物提示行、"任务"/"游戏"等分区标题)会用 Flash 默认字体名
/// **"Times New Roman"**;引擎把它当 `_serif` 设备字体解析,`load_device_font`
/// 第 1 步在 macOS/Windows 上会精确命中系统里**真正的** Times New Roman(纯拉丁),
/// 于是中文字形缺失、只剩 ASCII 的 `"* "` 和分隔号 `"--"` 被渲染 → 用户看到 "* --"。
/// 对这些名字跳过第 1 步精确匹配,直接落到下面的中文回退链 / 打包字体,即可补上中文。
const LATIN_ONLY_DEVICE_FONTS: &[&str] = &[
    "Times New Roman",
    "Times",
    "Arial",
    "Helvetica",
    "Helvetica Neue",
    "Arial Narrow",
    "Segoe UI",
    "Trebuchet MS",
    "Calibri",
    "Tahoma",
    "Verdana",
    "Georgia",
    "Courier New",
    "Courier",
    "Consolas",
];

/// 仅本客户端的设备字体使用中文回退。嵌入字体与其他 Ruffle 宿主不受影响。
/// 设置 MOLE_CJK_DEVICE_FONTS=0 可恢复纯拉丁字体精确匹配。
fn mole_cjk_device_fonts() -> bool {
    use std::sync::OnceLock;
    static FLAG: OnceLock<bool> = OnceLock::new();
    *FLAG.get_or_init(|| std::env::var("MOLE_CJK_DEVICE_FONTS").as_deref() != Ok("0"))
}

/// 设备字体回退顺序:任何字体名都先试精确匹配,失败再依次退到这些
/// “一定带中文”的字体,保证摩尔庄园的动态文本(玩家名/聊天/系统提示)能显示中文。
const FONT_FALLBACKS: &[&str] = &[
    "PingFang SC",      // macOS / iOS
    "Microsoft YaHei",  // Windows
    "Noto Sans CJK SC", // Linux / Android
    "Source Han Sans SC",
    "Heiti SC",
    "STHeiti",
    "Arial Unicode MS",
    "Hiragino Sans GB",
];

/// 打包进二进制的中文+拉丁兜底字体:**PingFang SC Regular(苹方,iOS 原生高清字体)** 子集
/// (ASCII+标点+全部常用汉字 U+4E00-9FFF+假名,CFF 轮廓,~8.5MB)。iOS 真机沙盒读不到系统
/// 中文字体(/System/Library/Fonts/Core 不可读)、fontdb 按名查 PingFang 全失败时用它兜底,
/// 保证动态文本(玩家名/聊天/输入)不缺字且是 iOS 原生观感。ttf_parser 0.25 的 outline_glyph
/// 支持 CFF;`include_bytes!` 编进 .rodata,`FontFileData::new(BUNDLED_FONT)` 对 &'static 零拷贝。
const BUNDLED_FONT: &[u8] = include_bytes!("../assets/molefont.ttf");

/// 主 SWF 加载失败标志:`MoleUiBackend` 收到引擎的失败回调时置位,平台壳在主循环里消费它、
/// 退避几秒后重新调 `fetch_root_movie`。不处理的话一次网络抖动就永久黑屏(官方服确实会这样)。
pub static ROOT_LOAD_FAILED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// MoleRuffle 的 `UiBackend`。
///
/// 默认的 `NullUiBackend` 不提供任何设备字体,导致摩尔庄园所有动态文本
/// (`_sans`/`_serif`)“text will be missing”。这里用系统字体库(fontdb)
/// 实现 `load_device_font`:游戏要什么字体名就给什么,找不到就回退到带中文的字体。
/// 其余方法全部 no-op(本客户端不需要剪贴板/对话框等)。
#[derive(Clone)]
pub struct MoleUiBackend {
    /// 系统字体库(后台线程扫描,首次用到时才等它扫完,见 [`FontLibrary`])。
    fonts: Arc<FontLibrary>,
    /// 应用内剪贴板兜底(移动端无系统剪贴板时用;桌面也作镜像)。
    clip: Arc<std::sync::Mutex<String>>,
    /// 是否需要弹出软键盘:Flash 文本框聚焦时引擎调 open_virtual_keyboard 置 true,
    /// 失焦置 false。平台壳轮询此标志去 set_ime_allowed(显示/隐藏 iOS 软键盘)。
    kbd: Arc<std::sync::atomic::AtomicBool>,
}

impl MoleUiBackend {
    /// 加载系统字体(mac=PingFang / win=YaHei / iOS=PingFang / Android=Noto CJK)。
    ///
    /// 扫描放在后台线程(两千多个字体面,实测 25~150ms,原先挡在主 SWF 请求发出之前);
    /// 第一次真正要字体时才等它扫完——登录页第一个设备字体请求出现在启动后约 7 秒,实际不会等。
    pub fn with_system_fonts() -> Self {
        let loading = std::thread::Builder::new()
            .name("mole-fontdb".into())
            .spawn(scan_system_fonts)
            .ok();
        Self {
            fonts: Arc::new(FontLibrary {
                db: std::sync::Mutex::new(None),
                loading: std::sync::Mutex::new(loading),
            }),
            clip: Arc::new(std::sync::Mutex::new(String::new())),
            kbd: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }
}

/// 后台扫描中的系统字体库。
pub struct FontLibrary {
    db: std::sync::Mutex<Option<fontdb::Database>>,
    loading: std::sync::Mutex<Option<std::thread::JoinHandle<fontdb::Database>>>,
}

impl FontLibrary {
    /// 取字体库(还在扫描就等它扫完;扫描线程起不来或崩了就当场同步扫一遍)。
    fn get(&self) -> std::sync::MutexGuard<'_, Option<fontdb::Database>> {
        let mut db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        if db.is_none() {
            let handle = self
                .loading
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            let started = std::time::Instant::now();
            let scanned = handle
                .and_then(|h| h.join().ok())
                .unwrap_or_else(scan_system_fonts);
            let waited = started.elapsed().as_millis();
            if waited > 5 {
                tracing::info!("等待字体库扫描 {waited}ms");
            }
            *db = Some(scanned);
        }
        db
    }
}

/// 扫描系统字体目录。
/// 设置界面用的中文字体:按常见中文字体族名依次找,返回(字体文件字节, 集合内序号)。
/// 只在设置界面第一次打开时调用一次(要扫描系统字体,桌面约几十毫秒)。
pub fn cjk_font_data() -> Option<(Vec<u8>, u32)> {
    let db = scan_system_fonts();
    let families = [
        "PingFang SC",
        "Hiragino Sans GB",
        "Heiti SC",
        "Microsoft YaHei",
        "Microsoft YaHei UI",
        "Noto Sans CJK SC",
        "Noto Sans SC",
        "Source Han Sans SC",
        "WenQuanYi Micro Hei",
        "Droid Sans Fallback",
    ];
    for family in families {
        let query = fontdb::Query {
            families: &[fontdb::Family::Name(family)],
            ..Default::default()
        };
        if let Some(id) = db.query(&query)
            && let Some(found) = db.with_face_data(id, |data, index| (data.to_vec(), index))
        {
            tracing::info!("设置界面字体:{family}");
            return Some(found);
        }
    }
    // 兜底:任何声明支持中文(按名字猜)的字体
    db.faces()
        .find(|f| {
            f.families
                .iter()
                .any(|(n, _)| n.contains("CJK") || n.contains("Hei") || n.contains("Song"))
        })
        .and_then(|f| db.with_face_data(f.id, |data, index| (data.to_vec(), index)))
}

fn scan_system_fonts() -> fontdb::Database {
    let started = std::time::Instant::now();
    {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        // iOS/Android 上 `load_system_fonts` 常找不到系统字体目录(返回 0),
        // 这里显式补上各平台的系统字体路径,确保有中文字体可回退。
        for dir in [
            "/System/Library/Fonts",              // iOS / macOS
            "/System/Library/Fonts/Core",         // iOS 核心字体(含 PingFang)
            "/System/Library/Fonts/Cache",        // iOS
            "/System/Library/Fonts/Supplemental", // macOS(Arial Unicode 等)
            "/system/fonts",                      // Android(Noto CJK)
            "/system/font",
            "/data/fonts",
        ] {
            db.load_fonts_dir(dir);
        }
        tracing::info!(
            "MoleUiBackend: 载入 {} 个字体面(后台扫描 {}ms)",
            db.len(),
            started.elapsed().as_millis()
        );
        db
    }
}

impl MoleUiBackend {
    /// 平台壳取这个标志:为 true 时该弹软键盘(set_ime_allowed(true)),false 时收起。
    pub fn keyboard_flag(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.kbd.clone()
    }

    fn try_register(
        &self,
        family: &str,
        query: &FontQuery,
        register: &mut dyn FnMut(FontDefinition),
    ) -> bool {
        let q = fontdb::Query {
            families: &[fontdb::Family::Name(family)],
            weight: if query.is_bold {
                fontdb::Weight::BOLD
            } else {
                fontdb::Weight::NORMAL
            },
            style: if query.is_italic {
                fontdb::Style::Italic
            } else {
                fontdb::Style::Normal
            },
            ..Default::default()
        };
        let mut guard = self.fonts.get();
        let Some(fonts) = guard.as_mut() else {
            return false;
        };
        let Some(id) = fonts.query(&q) else {
            return false;
        };
        // ★共享映射,不复制★:原先这里 `data.to_vec()` 把整个字体文件复制进堆,而且每个
        // (字体名, 粗, 斜)组合各复制一份 —— 苹方 PingFang.ttc 有 78MB,登录页就被复制了 4 次
        // (实测 313MB 物理内存,外加 4 次主线程上的整份拷贝)。`make_shared_face_data` 把文件
        // 映射进来并让同一文件的所有字体面共用这一份;映射页由文件支撑、按需换入,不计入物理足迹。
        // SAFETY: 映射的是只读的系统字体文件。与上游 Ruffle 桌面版同样的前提:进程运行期间
        // 系统不会就地截断/改写这些文件(系统更新是整文件替换,旧映射仍然有效)。
        let Some((data, index)) = (unsafe { fonts.make_shared_face_data(id) }) else {
            return false;
        };
        drop(guard);
        // 仍有未列入名单的拉丁字体（例如 Arial Black）。只在注册时查一次
        // cmap，使用集合中实际选中的字面。保留不提供普通拉丁文本的符号字体。
        if mole_cjk_device_fonts() {
            let Ok(face) = ttf_parser::Face::parse(data.as_ref().as_ref(), index) else {
                return false;
            };
            let has = |ch| face.glyph_index(ch).is_some_and(|id| id.0 != 0);
            if "AaZz09".chars().all(has) && !"地图拉姆好友".chars().any(has) {
                return false;
            }
        }
        register(FontDefinition::FontFile {
            name: query.name.clone(),
            is_bold: query.is_bold,
            is_italic: query.is_italic,
            data: FontFileData::new_shared(data),
            index,
        });
        true
    }
}

impl UiBackend for MoleUiBackend {
    fn load_device_font(&self, query: &FontQuery, register: &mut dyn FnMut(FontDefinition)) {
        // 0) 游戏请求的是已知纯拉丁字体名
        //    (Times New Roman / Arial / Tahoma …)时,跳过第 1 步的系统精确匹配
        //    ——否则 macOS/Windows 会命中真正的纯拉丁字体,导致中文缺字(世界地图
        //    提示行显示 "* --")。直接落到下面的中文回退链 / 打包字体来补中文。
        let skip_exact = mole_cjk_device_fonts()
            && LATIN_ONLY_DEVICE_FONTS
                .iter()
                .any(|n| n.eq_ignore_ascii_case(query.name.trim()));

        // 1) 先按游戏请求的确切字体名找
        if !skip_exact && self.try_register(&query.name, query, register) {
            return;
        }
        // 2) 退到系统里带中文的字体(macOS/Windows 通常命中)
        for fallback in FONT_FALLBACKS {
            if self.try_register(fallback, query, register) {
                tracing::debug!("字体 '{}' 回退到 '{}'", query.name, fallback);
                return;
            }
        }
        // 3) ★ 最终兜底:用**打包进二进制**的 CJK+拉丁字体。iOS 真机沙盒读不到
        //    /System/Library/Fonts/Core(PingFang 等),fontdb 按名查全失败 → 上面两步都不命中,
        //    动态文本(玩家名/聊天/系统提示)会缺字/渲染异常。打包字体保证任何 device font 请求
        //    (含 'Tahoma' 等)都有可用字形。FontFileData::new 对 &'static 切片零拷贝(11MB 留在
        //    .rodata,只包一个小 Arc 指针),所有名字共享同一份字节。
        register(FontDefinition::FontFile {
            name: query.name.clone(),
            is_bold: query.is_bold,
            is_italic: query.is_italic,
            data: FontFileData::new(BUNDLED_FONT),
            index: 0,
        });
        tracing::debug!("字体 '{}' 用打包字体兜底", query.name);
    }

    fn mouse_visible(&self) -> bool {
        true
    }
    fn set_mouse_visible(&mut self, _visible: bool) {}
    fn set_mouse_cursor(&mut self, _cursor: MouseCursor) {}
    fn clipboard_content(&mut self) -> String {
        // 桌面:读系统剪贴板(arboard);iOS:读系统剪贴板(UIPasteboard);
        // 都失败/Android:用应用内兜底。
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                if let Ok(text) = cb.get_text() {
                    return text;
                }
            }
        }
        #[cfg(target_os = "ios")]
        {
            // 1) UIPasteControl 授权后投递的内容优先(绕过 iOS16+ 隐私拦截)
            if let Some(text) = paste_bridge::peek() {
                return text;
            }
            // 2) 同 app 内复制的内容(.string 不受隐私限制)
            if let Some(text) = ios_clipboard::get() {
                return text;
            }
        }
        self.clip.lock().map(|s| s.clone()).unwrap_or_default()
    }
    fn set_clipboard_content(&mut self, content: String) {
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                let _ = cb.set_text(content.clone());
            }
        }
        #[cfg(target_os = "ios")]
        {
            ios_clipboard::set(&content);
        }
        // 应用内镜像兜底(系统剪贴板不可用时仍能应用内复制粘贴)
        if let Ok(mut s) = self.clip.lock() {
            *s = content;
        }
    }
    fn set_fullscreen(&mut self, _is_full: bool) -> Result<(), FullscreenError> {
        Ok(())
    }
    fn display_root_movie_download_failed_message(&self, invalid_swf: bool, fetch_error: String) {
        // 主 SWF 下载失败(导航层的重试与对冲都用尽了)。引擎到此为止不会再试,屏幕就一直黑着。
        // 置个标志,由平台壳退避后重新发起(见 ROOT_LOAD_FAILED)。
        tracing::warn!(
            "主 SWF 加载失败({}): {fetch_error}",
            if invalid_swf {
                "内容无效"
            } else {
                "下载失败"
            }
        );
        ROOT_LOAD_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    fn message(&self, _message: &str) {}
    fn display_unsupported_video(&self, _url: Url) {}
    fn sort_device_fonts(
        &self,
        _query: &FontQuery,
        _register: &mut dyn FnMut(FontDefinition),
    ) -> Vec<FontQuery> {
        Vec::new()
    }
    fn open_virtual_keyboard(&self) {
        // 在两个可编辑文本框间切换时，可能只收到打开通知。
        #[cfg(target_os = "ios")]
        paste_bridge::clear();
        // Flash 文本框聚焦:请求弹软键盘(平台壳轮询 keyboard_flag 去 set_ime_allowed)
        self.kbd.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    fn close_virtual_keyboard(&self) {
        #[cfg(target_os = "ios")]
        paste_bridge::clear();
        self.kbd.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    fn language(&self) -> LanguageIdentifier {
        "zh-CN".parse().expect("合法 language id")
    }
    fn display_file_open_dialog(
        &mut self,
        _filters: Vec<FileFilter>,
    ) -> Option<DialogResultFuture> {
        None
    }
    fn display_file_open_dialog_multiple(
        &mut self,
        _filters: Vec<FileFilter>,
    ) -> Option<MultiDialogResultFuture> {
        None
    }
    fn close_file_dialog(&mut self) {}
    fn display_file_save_dialog(
        &mut self,
        _file_name: String,
        _domain: String,
    ) -> Option<DialogResultFuture> {
        None
    }
}

#[cfg(any(target_os = "ios", test))]
pub mod paste_bridge;

/// iOS 系统剪贴板(UIPasteboard)。让游戏内的复制/粘贴与 iOS 系统剪贴板互通——
/// 比如登录时可粘贴从密码管理器复制的账号密码。
///
/// 调用发生在 winit 主线程的 player tick 内(单线程事件循环),满足 UIKit 主线程要求。
/// 读剪贴板会触发 iOS 的「X 从 Y 粘贴」提示横幅,属系统正常行为。
#[cfg(target_os = "ios")]
mod ios_clipboard {
    use objc2_foundation::NSString;
    use objc2_ui_kit::UIPasteboard;

    pub fn get() -> Option<String> {
        // SAFETY: 主线程调用;generalPasteboard/string 是标准只读 API。
        // 注意:iOS 16+ 对“外部 app 设置的内容”做隐私保护——程序化读 .string 会被系统拦截
        //   返回 nil(hasStrings 仍为 true),需走系统授权(真机会弹“允许粘贴”;模拟器静默拒绝)。
        //   同 app 内复制的内容不受此限。读不到时上层会回退到应用内镜像 self.clip。
        unsafe {
            let pb = UIPasteboard::generalPasteboard();
            pb.string().map(|s| s.to_string())
        }
    }

    pub fn set(text: &str) {
        // SAFETY: 主线程调用;setString 接受可空 NSString。
        unsafe {
            let pb = UIPasteboard::generalPasteboard();
            let ns = NSString::from_str(text);
            pb.setString(Some(&ns));
        }
    }
}

/// 仅手机宿主调用。无法读取物理内存时保留引擎默认值。
#[cfg(any(test, target_os = "ios", target_os = "android"))]
fn use_mobile_gc(ram_mib: u64, flag: Option<&str>, ios_bag_gc: bool) -> bool {
    match flag {
        Some("0") => false,
        Some("1") => true,
        // 大内存 iOS 也需要分片起搏，才能在背包预览退场时偿还旧资源的回收债务。
        _ => ram_mib != 0 && (ram_mib <= 4096 || ios_bag_gc),
    }
}

#[test]
fn mobile_gc_only_targets_small_devices_or_ios_with_bag_pacing() {
    assert!(!use_mobile_gc(0, None, true));
    assert!(use_mobile_gc(4096, None, false));
    assert!(!use_mobile_gc(4097, None, false));
    assert!(use_mobile_gc(11569, None, true));
    assert!(!use_mobile_gc(11569, Some("0"), true));
    assert!(!use_mobile_gc(2048, Some("0"), false));
    assert!(use_mobile_gc(8192, Some("1"), false));
}

#[cfg(test)]
mod startup_audio_tests {
    use super::*;

    #[test]
    fn mute_all_before_first_frame_without_changing_normal_volume() {
        let player = PlayerBuilder::new().build();
        let mut player = player.lock().unwrap();
        for (flag, volume) in [(None, 0.375), (Some("0"), 0.375), (Some("1"), 0.0)] {
            player.set_volume(0.375);
            apply_mute(&mut player, flag);
            assert_eq!(player.volume(), volume, "MOLE_MUTE={flag:?}");
        }
        assert!(FLAG_KEYS.contains(&"MOLE_MUTE"));
    }
}
