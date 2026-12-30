//! MoleRuffle 桌面壳(Windows / macOS / Linux)
//!
//! 一个最小化的 winit + wgpu 原生窗口,内嵌 Ruffle 引擎,
//! 开箱即把 `http://mole.61.com/Client.swf` 在线加载并进入游戏。
//!
//! 关键点:
//!   - tokio 运行时手动创建并在每个事件回调里 `enter()`,
//!     否则 reqwest 网络/裸 TCP socket 的异步任务跑不起来。
//!   - winit 事件循环必须在主线程(故 `main` 不用 `#[tokio::main]`)。
//!   - 摩尔庄园专属配置(spoof / base / socket 放行 / 中文字体)全在 `moleruffle-core`。

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ruffle_core::backend::navigator::{OwnedFuture, SocketMode};
use ruffle_core::events::{ImeEvent, MouseButton as RuffleButton, MouseWheelDelta};
use ruffle_core::{FloatDuration, Player, PlayerBuilder, PlayerEvent};
use ruffle_render::quality::StageQuality;
use ruffle_frontend_utils::backends::audio::CpalAudioBackend;
use ruffle_frontend_utils::backends::navigator::{ExternalNavigatorBackend, FutureSpawner};
use ruffle_frontend_utils::content::{ContentDescriptor, PlayingContent};
use ruffle_render::backend::ViewportDimensions;
use ruffle_render_wgpu::backend::WgpuRenderBackend;

use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
// LogicalSize 只在桌面用(iOS 不设 inner_size,见 resumed)
#[cfg(not(target_os = "ios"))]
use winit::dpi::LogicalSize;
#[cfg(target_os = "ios")]
use winit::event::TouchPhase;
use winit::event::{
    ElementState, Ime, Modifiers, MouseButton, MouseScrollDelta, Touch, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

use moleruffle_core as mole;

/// iOS 绿色多行调试 HUD(原生 UILabel 叠层,不吃触摸)。
#[cfg(target_os = "ios")]
#[allow(dead_code)]
mod ios_debug_hud;
/// iOS 屏幕虚拟手柄(方向键+空格+切换钮,原生叠层 + 坐标命中注入按键)。
#[cfg(target_os = "ios")]
mod ios_gamepad;
#[cfg(target_os = "ios")]
mod ios_disconnect;
#[cfg(target_os = "ios")]
mod ios_login;
#[cfg(target_os = "ios")]
mod ios_scene;
/// iOS 纯触摸复制/粘贴工具条(原生 UIView 叠层)。
#[cfg(target_os = "ios")]
mod ios_textbar;
#[cfg(any(target_os = "ios", test))]
mod ios_pacing;
#[cfg(any(all(target_os = "ios", target_abi = "sim"), test))]
mod ios_frame_gap;
mod keymap;
mod pointer;
/// 虚拟手柄自适应布局(纯函数;iOS 用,安卓壳按此移植;桌面仅跑单测)。
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
mod pad_layout;
#[cfg(not(target_os = "android"))]
mod settings_ui;
#[cfg(not(target_os = "android"))]
mod overlay_input;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod window_state;

/// winit 自定义事件:把 Ruffle 的异步任务调度回事件循环线程执行。
enum UserEvent {
    TaskPoll(async_task::Runnable),
    #[cfg(target_os = "ios")]
    SceneChanged,
}

/// Ruffle 的 `FutureSpawner`:把异步任务(网络 fetch、socket 等)
/// 通过事件循环代理调度回主线程逐步 poll。
#[derive(Clone)]
struct MoleExecutor {
    proxy: EventLoopProxy<UserEvent>,
}

impl<E: std::error::Error + 'static> FutureSpawner<E> for MoleExecutor {
    fn spawn(&self, future: OwnedFuture<(), E>) {
        let future = async move {
            if let Err(e) = future.await {
                tracing::error!("async task 出错: {e}");
            }
        };
        let proxy = self.proxy.clone();
        let schedule = move |runnable| {
            let _ = proxy.send_event(UserEvent::TaskPoll(runnable));
        };
        let (runnable, task) = async_task::spawn_local(future, schedule);
        task.detach();
        runnable.schedule();
    }
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    runtime: tokio::runtime::Runtime,
    window: Option<Arc<Window>>,
    player: Option<Arc<Mutex<Player>>>,
    mouse_pos: PhysicalPosition<f64>,
    #[cfg(target_os = "ios")]
    game_touch: pointer::Contact,
    modifiers: Modifiers,
    last_tick: Instant,
    #[cfg(target_os = "ios")]
    display_clock: ios_pacing::DisplayClock,
    #[cfg(all(target_os = "ios", target_abi = "sim"))]
    frame_gap: Option<ios_frame_gap::FrameGap>,
    #[cfg(target_os = "ios")]
    disconnect: ios_disconnect::Watch,
    /// 游戏内高级设置浮层(见 settings_ui.rs)。
    #[cfg(not(target_os = "android"))]
    settings_ui: Option<settings_ui::SettingsUi>,
    /// 设置浮层需要重新运行一帧(启动、尺寸变化、刚关闭)。
    #[cfg(not(target_os = "android"))]
    settings_ui_dirty: bool,
    /// 虚拟手柄偏好:(是否总是叠放, 不透明度),见设置项 MOLE_PAD_LAYOUT / MOLE_PAD_OPACITY。
    #[cfg_attr(not(target_os = "ios"), allow(dead_code))]
    pad_prefs: (bool, f64),
    /// 刚从后台回来(suspended 之后):下一次 tick 只推进一帧(见 `clamp_tick_dt`)。
    resume_pending: bool,
    /// 时间差钳制的累计统计:(被钳次数, 被丢弃的总毫秒),限频打日志用。
    dt_clamped: (u32, f64),
    last_dt_clamp_log: Instant,
    /// 当前按住的键盘键(失焦时统一补发抬起,防卡键)。
    keys_held: std::collections::HashSet<ruffle_core::events::KeyDescriptor>,
    frames: u64,
    /// 上次主动重置纹理池的时刻,限频用(避免反复重建 surface 卡顿)。
    last_pool_trim: Instant,
    /// 上次内存观测/守卫评估的时刻。锁帧后 RedrawRequested 稀疏,故守卫改时间驱动(在 about_to_wait)。
    last_mem_check: Instant,
    /// 上次打 [内存分类] 的时刻(每 10 秒一行)。
    last_mem_breakdown: Instant,
    /// 上次同步给引擎的绘制尺寸(物理像素),用于检测 iOS 布局/旋转后的尺寸变化。
    viewport: (u32, u32),
    /// 软键盘请求标志(来自 MoleUiBackend)+ 当前是否已开启,用于按需 set_ime_allowed。
    kbd: Option<Arc<AtomicBool>>,
    /// 主 SWF 加载失败后的退避重试。见 mole::ROOT_LOAD_FAILED。
    root_retry: mole::RootMovieRetry,
    kbd_on: bool,
    #[cfg(target_os = "ios")]
    native_login: bool,
    /// iOS 纯触摸复制/粘贴工具条(文本框聚焦时显示)。
    #[cfg(target_os = "ios")]
    textbar: Option<ios_textbar::TextBar>,
    /// 渲染后端 + GPU 名(build_player 时从 wgpu adapter 抓,给 HUD 显示)。
    render_api: String,
    /// 上次 HUD 取样时的渲染帧数,用于算实时 FPS。
    last_hud_frames: u64,
    /// 上次 HUD 取样时的累计逐出数,用于算每秒逐出数。
    last_evict: u64,
    /// 上次执行库位图逐出的时刻(Phase 2-A 实验:定期逐出以观测真实内存是否回落)。
    last_evict_run: Instant,
    /// 上次取样的离屏池累计创建字节,用于算池 churn 速率(MB/s)。
    last_offscreen: u64,
    /// 上次取样的 create_empty 累计创建字节,用于算 create_empty churn 速率(MB/s)。
    last_empty: u64,
    /// 上次一帧 render() 的 CPU 耗时(微秒),桌面性能基线用(构建+提交命令的 CPU 成本,不含 GPU 异步执行)。
    last_render_us: u128,
    /// [perf] 统计窗口内 render() 的累计耗时 / 帧数 / 最大值(微秒)。单帧读数抖动大,前后对比用平均值。
    perf_render_sum_us: u128,
    perf_render_n: u32,
    perf_render_max_us: u128,
    /// [perf] 统计窗口内 player.tick()(脚本、时间轴、事件 —— 逻辑帧)的累计 / 最大耗时(微秒),
    /// 与窗口起点。用来判断游戏内的瓶颈在逻辑还是渲染。
    perf_tick_sum_us: u128,
    perf_tick_max_us: u128,
    perf_tick_window: Instant,
    /// [perf] 上次取样时 wgpu-core 观测计数器的累计值(通道 / 拷贝段 / 绘制),取差值算每帧数量。
    perf_gpu_last: [usize; 4],
    /// [perf] 上次取样时各来源通道数的累计值(下标见 ruffle_render::evict::PassKind)。
    perf_kind_last: [usize; ruffle_render::evict::PASS_KIND_COUNT],
    /// [perf] 上次取样时脏矩形统计的累计值(见 ruffle_render::evict::DIRTY_STATS)。
    perf_dirty_last: [usize; 7],
    /// [perf] 上次取样时烘焙记忆统计的累计值(见 ruffle_render::evict::CAB_MEMO_STATS)。
    perf_memo_last: [usize; 4],
    /// [perf] 上次取样时形状细分 + 位图解码统计的累计值(见 ruffle_render::evict::SHAPE_STATS /
    /// BITMAP_DECODE_STATS,后两项是解码)。
    perf_shape_last: [usize; 8],
    /// [perf] 上次取样时位图预解码统计的累计值(见 ruffle_render::evict::PREDECODE_STATS)。
    perf_predecode_last: [usize; 8],
    /// [perf] 上次取样时每帧分段计时的累计值(见 ruffle_render::evict::FRAME_TIMING)。
    perf_frame_last: [u64; 4],
    /// [perf] 上次取样时混合层按范围绘制统计的累计值(见 ruffle_render::evict::BLEND_BOUNDS_STATS)。
    perf_blend_last: [usize; 4],
    /// [perf] 上次取样时空纹理复用统计的累计值(见 ruffle_render::evict::EMPTY_REUSE_STATS)。
    perf_empty_last: [usize; 4],
    /// iOS [perf] 行的统计窗口起点(按墙钟出行)。
    #[cfg(target_os = "ios")]
    perf_window_start: Instant,
    /// 延迟测量:最近一次尚未被渲染消费的输入(点击/按键)时刻。
    /// 下一次 redraw_now 消费并打印"输入→本帧提交"的客户端延迟(不含 present 与服务器往返)。
    #[cfg(not(target_os = "ios"))]
    pending_input: Option<Instant>,
    /// iOS 绿色调试 HUD(左上角实时 FPS/内存/网络/渲染API/内核/温度)。
    #[cfg(target_os = "ios")]
    hud: Option<ios_debug_hud::DebugHud>,
    /// iOS 屏幕虚拟手柄(方向键+空格+切换钮)。
    #[cfg(target_os = "ios")]
    gamepad: Option<ios_gamepad::GamePad>,
    /// 正在按住虚拟手柄键的触摸:touch id → 键(支持按住持续走 + 多指同时按方向+空格)。
    #[cfg(target_os = "ios")]
    gamepad_touches: std::collections::HashMap<u64, GamepadTouch>,
}

/// 进入 tokio 运行时上下文(reqwest / socket 异步依赖它)。
macro_rules! enter_runtime {
    ($self:ident) => {
        let _guard = $self.runtime.enter();
    };
}

/// 渲染表面 / 视口尺寸(物理像素)。
///
/// iOS 用 `outer_size`(整个全屏 view),**不要**用 `inner_size`(安全区,内缩且偏小):
/// 一根正在按虚拟手柄的手指。
#[derive(Clone, Copy)]
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
enum GamepadTouch {
    /// 按着空格等单键。
    Key(keymap::GamepadKey),
    /// 按在十字区:当前方向(随滑动更新,可斜走)。
    DPad(pad_layout::Dirs),
    /// 点切换钮的那次触摸:后续移动/抬起一并吞掉,不漏给游戏。
    Swallow,
}

impl GamepadTouch {
    #[cfg_attr(not(target_os = "ios"), allow(dead_code))]
    fn keys(self) -> Vec<keymap::GamepadKey> {
        use keymap::GamepadKey::*;
        match self {
            Self::Key(k) => vec![k],
            Self::DPad(d) => [Up, Down, Left, Right]
                .into_iter()
                .zip(d)
                .filter_map(|(k, on)| on.then_some(k))
                .collect(),
            Self::Swallow => Vec::new(),
        }
    }
}

/// winit iOS 的 `Touch.location` 是相对全屏 window 的坐标、CAMetalLayer 也是全屏;
/// 若拿安全区尺寸当 viewport,渲染会被拉伸,且触摸坐标空间(全屏)≠ viewport(安全区)
/// → 触摸偏移(越靠边偏越多)。桌面用 `inner_size`(客户区,排除标题栏)。
fn surface_dims(window: &Window) -> (u32, u32) {
    #[cfg(target_os = "ios")]
    let s = window.outer_size();
    #[cfg(not(target_os = "ios"))]
    let s = window.inner_size();
    (s.width.max(1), s.height.max(1))
}

/// 渲染降采样系数。**1.0 = 全原生分辨率(最高清)**,iOS 也用 1.0。
///
/// 内存真相(真机 JetsamEvent 实测):进游戏世界/切场景被 signal 9 杀,死因 `per-process-limit`、
/// 死时足迹 **3386MB**——撞的是 iOS 默认单 app 内存墙(12GB 机型默认仅给 ~3.4GB,跟 8GB 机型差不多)。
/// render_scale **确实**会放大 cacheAsBitmap/滤镜/blend 离屏目标(地图等),显存随面积平方增长,
/// 所以 1.0 比 0.7 更吃内存——但根因是内存墙太低 + 纹理池只进不出累积,不是分辨率本身。
///
/// 解法不再靠砍分辨率(0.6/0.7 换来的内存有限,画面却「纸糊」),而是:
/// ① `increased-memory-limit` entitlement 把墙抬到 ~9GB(见 ios/MoleRuffle.entitlements),1.0 峰值塞得下;
/// ② 运行时观测内存 + 余量过低时主动重置纹理池回收显存(见 RedrawRequested 里的 mem 逻辑)。
/// 故全平台统一 1.0 真高清。若极端机型仍紧,可临时降到 0.85(2438×1122,仍远超 960×560 源美术)。
// 实测纠正:摩尔庄园的显存/发热大头是**离屏渲染目标**(cacheAsBitmap/滤镜/帧缓冲,随 render_scale
// 面积平方缩放),不是源位图(register_bitmap 实测=0、库里 0 个 Bitmap)。故 render_scale 是同时
// 管内存与发热的主杠杆。iOS 取 0.8(2294×1056,离屏面积 −36%,明显降热,仍 >2x 源美术 960×560);桌面 1.0。
// 现在由设置项 MOLE_RENDER_SCALE(百分比,见 moleruffle-core settings.rs)决定,默认 iOS 80、其它 100;
// 启动时读一次(改了要重启)。
fn render_scale() -> f64 {
    static SCALE: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *SCALE.get_or_init(|| mole::settings::render_scale().clamp(0.5, 1.0))
}

/// 变换插值开关(MOLE_INTERP=1):逻辑仍锁 24fps,但渲染按 ~60fps 出帧,在两个逻辑帧之间
/// 插值每个显示对象的变换 → 显示更顺却不加速游戏。默认关(正常玩=24fps)。进程级缓存一次。
fn interp_enabled() -> bool {
    use std::sync::OnceLock;
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        matches!(
            std::env::var("MOLE_INTERP").as_deref(),
            Ok("1") | Ok("true") | Ok("on")
        )
    })
}

#[cfg(target_os = "ios")]
fn interp_budget_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("MOLE_INTERP_BUDGET").as_deref() != Ok("0"))
}

/// 自适应内存守卫阈值(iOS)。研究结论:~5GB 足迹里 ~3-4GB 是 Ruffle 不压缩的解码位图(动不了),
/// ~1GB 是纹理池(只进不出累积,**唯一可回收的大头**)。故守卫=按"距 jetsam 墙余量"主动清纹理池:
/// 余量本身已反映各设备墙高(iPhone 6143 / iPad 8191 / 老机型更低),同一套绝对阈值即自适应。
///   - SOFT:余量跌到这就提前回收(随累积上涨触发;大内存设备余量常年高于它→极少触发→几乎不卡)。
///   - URGENT:更紧急,缩短回收间隔抢救,逼近墙也能稳住、永不 OOM。
#[cfg(target_os = "ios")]
const MEM_SOFT_FLOOR_MB: u64 = 1500;
#[cfg(target_os = "ios")]
const MEM_URGENT_MB: u64 = 700;
/// 大加载预清阈值:navigator 报告有 .swf 请求(切场景/魔灵等小游戏)且余量低于此值时,
/// 抢在资源解码落地前催收+清池腾余量;余量充裕(>此值)则不打扰(force_gc 有一帧级停顿)。
#[cfg(target_os = "ios")]
const MEM_PRELOAD_TRIM_MB: u64 = 2500;

/// Phase 2-A 实验开关:iOS 无法设 env,用此常量开启"定期逐出库位图"以观测真实内存是否回落。
/// 测完(确认符号 vs shape填充 比例)再定方向:接到守卫 / 或上 Phase B 网格逐出。
// 实测结论:摩尔庄园库里 0 个 DefineBits 位图(逐出空集、无效),且内存在离屏目标不在源位图。
// 故关闭源位图逐出实验(它对本游戏无用且每 tick 刷日志);真正的省内存/降热靠上面的 render_scale。
#[cfg(target_os = "ios")]
const IOS_EVICT_EXPERIMENT: bool = false;

/// iOS 安全区留白(逻辑点)。winit 在 iOS 上 `outer_size` 是全屏、`inner_size`/`inner_position`
/// 是安全区,两者相减即四边留白(灵动岛/圆角/底部横条)。拿不到时按 0 处理。
#[cfg(target_os = "ios")]
fn safe_insets(window: &Window) -> pad_layout::Insets {
    let scale = window.scale_factor();
    let outer = window.outer_size();
    let inner = window.inner_size();
    let pos = window.inner_position().unwrap_or_default();
    let (ox, oy) = (outer.width as f64, outer.height as f64);
    let (ix, iy) = (pos.x as f64, pos.y as f64);
    let (iw, ih) = (inner.width as f64, inner.height as f64);
    pad_layout::Insets {
        left: (ix / scale).max(0.0),
        top: (iy / scale).max(0.0),
        right: ((ox - ix - iw) / scale).max(0.0),
        bottom: ((oy - iy - ih) / scale).max(0.0),
    }
}

/// 桌面没有安全区。
#[cfg(not(target_os = "ios"))]
fn safe_insets(_window: &Window) -> pad_layout::Insets {
    pad_layout::Insets::default()
}

/// 喂给 wgpu surface / 引擎 viewport 的渲染尺寸(物理像素 × render_scale())。
/// 注意:**触摸坐标也必须 ×render_scale()** 才与缩小后的 viewport 一致(见 Touch 处理),
/// 否则重蹈"viewport 与触摸坐标空间不一致 → 触摸偏移"的坑。
/// iOS 文本工具条是叠在**全屏** UIView 上的原生层,其布局/命中仍用未缩放的 `surface_dims`。
fn render_dims(window: &Window) -> (u32, u32) {
    let (w, h) = surface_dims(window);
    if render_scale() == 1.0 {
        return (w, h);
    }
    (
        ((w as f64 * render_scale()).max(1.0)) as u32,
        ((h as f64 * render_scale()).max(1.0)) as u32,
    )
}

/// 内嵌的 Ruffle 引擎 git rev(pin 在 Cargo.toml;ruffle_core 不导出库版本常量,故硬编码)。给 HUD 显示。
const RUFFLE_REV: &str = "Ruffle @304a3c9";

/// wgpu Backend → 友好字符串(给 HUD"渲染 API"行)。
#[cfg(target_os = "ios")]
fn backend_str(b: wgpu::Backend) -> &'static str {
    match b {
        wgpu::Backend::Metal => "Metal",
        wgpu::Backend::Vulkan => "Vulkan",
        wgpu::Backend::Dx12 => "Direct3D 12",
        wgpu::Backend::Gl => "OpenGL/GLES",
        wgpu::Backend::BrowserWebGpu => "WebGPU",
        wgpu::Backend::Noop => "Noop",
    }
}
#[cfg(not(target_os = "ios"))]
fn backend_str(b: wgpu::Backend) -> String {
    format!("{b:?}")
}

impl App {
    fn new(proxy: EventLoopProxy<UserEvent>) -> anyhow::Result<Self> {
        Ok(Self {
            proxy,
            runtime: tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?,
            window: None,
            player: None,
            mouse_pos: PhysicalPosition::new(0.0, 0.0),
            #[cfg(target_os = "ios")]
            game_touch: Default::default(),
            modifiers: Modifiers::default(),
            last_tick: Instant::now(),
            #[cfg(target_os = "ios")]
            display_clock: Default::default(),
            #[cfg(all(target_os = "ios", target_abi = "sim"))]
            frame_gap: None,
            #[cfg(target_os = "ios")]
            disconnect: Default::default(),
            #[cfg(not(target_os = "android"))]
            settings_ui: None,
            #[cfg(not(target_os = "android"))]
            settings_ui_dirty: true,
            #[cfg(not(target_os = "android"))]
            pad_prefs: settings_ui::boot_pad_prefs(),
            #[cfg(target_os = "android")]
            pad_prefs: (false, 1.0),
            resume_pending: false,
            dt_clamped: (0, 0.0),
            last_dt_clamp_log: Instant::now(),
            keys_held: std::collections::HashSet::new(),
            frames: 0,
            last_pool_trim: Instant::now(),
            last_mem_check: Instant::now(),
            last_mem_breakdown: Instant::now(),
            viewport: (0, 0),
            kbd: None,
            root_retry: mole::RootMovieRetry::default(),
            kbd_on: false,
            #[cfg(target_os = "ios")]
            native_login: false,
            #[cfg(target_os = "ios")]
            textbar: None,
            render_api: String::from("?"),
            last_hud_frames: 0,
            last_evict: 0,
            last_evict_run: Instant::now(),
            last_offscreen: 0,
            last_empty: 0,
            last_render_us: 0,
            perf_render_sum_us: 0,
            perf_render_n: 0,
            perf_render_max_us: 0,
            perf_tick_sum_us: 0,
            perf_tick_max_us: 0,
            perf_tick_window: Instant::now(),
            perf_gpu_last: [0; 4],
            perf_kind_last: [0; ruffle_render::evict::PASS_KIND_COUNT],
            perf_dirty_last: [0; 7],
            perf_memo_last: [0; 4],
            perf_shape_last: [0; 8],
            perf_predecode_last: [0; 8],
            perf_frame_last: [0; 4],
            perf_blend_last: [0; 4],
            perf_empty_last: [0; 4],
            #[cfg(target_os = "ios")]
            perf_window_start: Instant::now(),
            #[cfg(not(target_os = "ios"))]
            pending_input: None,
            #[cfg(target_os = "ios")]
            hud: None,
            #[cfg(target_os = "ios")]
            gamepad: None,
            #[cfg(target_os = "ios")]
            gamepad_touches: std::collections::HashMap::new(),
        })
    }

    fn build_player(
        &self,
        window: Arc<Window>,
        existing: Option<Box<dyn ruffle_render::backend::RenderBackend>>,
    ) -> (Arc<Mutex<Player>>, Arc<AtomicBool>, String) {
        // 渲染尺寸用 render_dims(iOS 已 ×render_scale() 降采样,省显存避免 jetsam)
        let (width, height) = render_dims(&window);

        // ★启动关键路径并行化★:最先建导航器并立即预取主 SWF(连 DNS 一起),再去建渲染器
        // (冷缓存时着色器编译约 0.5 秒)、扫字体库、初始化音频。原先这些全做完、build_player 返回后
        // 事件循环第一次轮询时请求才发出;白屏的主体是网络等待(剖析:主线程只忙 6~12%)。
        // 引擎稍后请求同一 URL 时由缓存层直接接手(见 CachingNavigator::prefetch)。
        // 音频:后端内部有不能跨线程的回调,只能在主线程建;这里先在后台线程把系统音频层预热
        // (查一次默认输出设备与配置,CoreAudio HAL 初始化实测 9~86ms),主线程稍后再建就快了。
        // 只在 macOS 上做:iOS 上 default_output_config 会新建并初始化一个 RemoteIO 再销毁,收益没验证过。
        #[cfg(target_os = "macos")]
        let _ = std::thread::Builder::new()
            .name("mole-audio-warm".into())
            .spawn(|| {
                use cpal::traits::{DeviceTrait, HostTrait};
                let started = Instant::now();
                if let Some(device) = cpal::default_host().default_output_device() {
                    let _ = device.default_output_config();
                }
                tracing::debug!("音频预热 {}ms", started.elapsed().as_millis());
            });
        let content = Rc::new(PlayingContent::DirectFile(ContentDescriptor::new_remote(
            mole::game_swf_url(),
        )));

        let navigator = ExternalNavigatorBackend::new(
            mole::game_base_url(),
            None,
            None,
            MoleExecutor {
                proxy: self.proxy.clone(),
            },
            None,
            false,
            HashSet::new(),
            SocketMode::Allow, // 等价桌面版 --tcp-connections allow
            content,
            mole::MoleNavigatorInterface,
        );
        // ★ 本地资源缓存(CDN 思路):静态资源 SWF/图片缓存到磁盘,二次加载秒开且免网络,
        //   缓解 mole.61.com 慢/抖动导致的"维护"与每次重下。socket/登录动态请求不走缓存。
        let navigator = mole::CachingNavigator::new(navigator, mole::cache_dir());
        navigator.load_overlay_index();

        if std::env::var("MOLE_PREFETCH").as_deref() != Ok("0") {
            navigator.prefetch(mole::server::selected().swf_url);
            // 版本清单:主 SWF 加载后第一件事就是请求它(带每次随机的防缓存串,服务器忽略该串),
            // 两者原本串行、各自都可能卡几秒;同时预取把等待从相加变成取最大值。
            // 预取网址也带一个随机串(与游戏一样防运营商透明缓存;匹配时忽略查询串)。
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos() % 9_000_000 + 1_000_000)
                .unwrap_or(1_234_567);
            navigator.prefetch_ignoring_query(&format!(
                "{}version/zzz_config.txt?{nonce}",
                mole::game_base_url()
            ));
        }

        // 自建 wgpu device(复刻 ruffle for_window_unsafe + request_device,只改两处省内存):
        //   ① memory_hints: MemoryUsage —— 让 Metal 分配器更紧凑,省 ~150-400MB 冗余(默认 Performance 偏大块预分配);
        //   ② max_texture_dimension_2d 封顶 4096 —— 摩尔庄园源美术仅 960×560,足够;挡病态超大纹理分配。
        // ruffle 把 wgpu 及 create_wgpu_instance / Descriptors::new / SwapChainTarget::new 都 pub 出来了,无需 fork。
        let (renderer, render_api) = if let Some(renderer) = existing {
            (renderer, self.render_api.clone())
        } else {
            use ruffle_render_wgpu::backend::create_wgpu_instance;
            use ruffle_render_wgpu::descriptors::Descriptors;
            use ruffle_render_wgpu::target::SwapChainTarget;

            let instance =
                create_wgpu_instance(wgpu::Backends::PRIMARY, wgpu::BackendOptions::default());
            let surface = unsafe {
                instance
                    .create_surface_unsafe(
                        wgpu::SurfaceTargetUnsafe::from_window(window.as_ref())
                            .expect("创建 wgpu surface target 失败"),
                    )
                    .expect("创建 wgpu surface 失败")
            };
            let adapter = futures::executor::block_on(instance.request_adapter(
                &wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    compatible_surface: Some(&surface),
                    force_fallback_adapter: false,
                },
            ))
            .expect("无可用 GPU 适配器");

            // 抓渲染后端 + GPU 名给 HUD(必须在 adapter 被 move 进 Descriptors::new 之前)。
            let info = adapter.get_info();
            let render_api = format!("{} · {}", backend_str(info.backend), info.name);

            // limits:复刻 ruffle request_device(GLES3 起步 → 抬到适配器上限),仅多封顶纹理尺寸。
            let mut limits = wgpu::Limits::downlevel_webgl2_defaults();
            limits = limits.using_resolution(adapter.limits());
            limits = limits.using_alignment(adapter.limits());
            limits.max_uniform_buffer_binding_size =
                adapter.limits().max_uniform_buffer_binding_size;
            limits.max_inter_stage_shader_components =
                adapter.limits().max_inter_stage_shader_components;
            limits.max_color_attachments = 4;
            limits.max_texture_dimension_2d = limits.max_texture_dimension_2d.min(4096);

            let mut features = wgpu::Features::empty();
            for feature in [
                wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES,
                wgpu::Features::TEXTURE_COMPRESSION_BC,
                wgpu::Features::FLOAT32_FILTERABLE,
            ] {
                if adapter.features().contains(feature) {
                    features |= feature;
                }
            }

            // 分配器提示按平台:iOS 用 MemoryUsage(紧凑省内存,避 jetsam);桌面用 Performance
            // (更大块少次数的次分配,分配更快、运行时抖动更小,桌面内存不缺,换性能)。
            #[cfg(target_os = "ios")]
            let memory_hints = wgpu::MemoryHints::MemoryUsage;
            #[cfg(not(target_os = "ios"))]
            let memory_hints = wgpu::MemoryHints::Performance;

            let (device, queue) =
                futures::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                    label: None,
                    required_features: features,
                    required_limits: limits,
                    memory_hints,
                    trace: wgpu::Trace::Off,
                    experimental_features: wgpu::ExperimentalFeatures::disabled(),
                }))
                .expect("创建 wgpu device 失败");

            let descriptors = Descriptors::new(instance, adapter, device, queue);
            let target = SwapChainTarget::new(
                surface,
                &descriptors.adapter,
                (width, height),
                &descriptors.device,
            );
            let descriptors = std::sync::Arc::new(descriptors);
            let _ = GPU_DEVICE.set(descriptors.device.clone());
            // 后台预建滤镜/离屏表面的渲染管线(ruffle-fork descriptors.rs)。不预建的话它们在登录页
            // 首次出现发光/模糊时在主线程上编译,卡 100~170ms;现在主 SWF 还在下载,正好空闲。
            // vendor/wgpu-hal 补丁的编译期绊线:补丁没被用上时这里编译失败(见 vendor/wgpu-hal/MOLERUFFLE.md)。
            const _: bool = wgpu::hal::MOLERUFFLE_PATCHED_METAL_COMPILE_UNLOCKED;
            // 后台预建只对 Metal / Vulkan 有意义:GL 后端编译期间持有 GL 上下文锁,预建反而挡主线程。
            // MOLE_PREWARM=0 关掉(对照用)。
            let backend = descriptors.adapter.get_info().backend;
            if matches!(backend, wgpu::Backend::Metal | wgpu::Backend::Vulkan)
                && std::env::var("MOLE_PREWARM").as_deref() != Ok("0")
            {
                use ruffle_render_wgpu::target::RenderTarget;
                let _ = ruffle_render_wgpu::descriptors::spawn_pipeline_prewarm(
                    descriptors.clone(),
                    mole::default_stage_quality(),
                    Some(target.format()),
                );
            }
            let surface_format = {
                use ruffle_render_wgpu::target::RenderTarget;
                target.format()
            };
            #[cfg_attr(target_os = "android", allow(unused_mut))]
            let mut backend =
                WgpuRenderBackend::new(descriptors, target).expect("创建 wgpu 渲染后端失败");
            // 游戏内设置浮层:每帧上屏前在画面最上面再画一层(见 settings_ui.rs)。
            #[cfg(not(target_os = "android"))]
            if let Some(ui) = &self.settings_ui {
                backend.set_overlay(Some(ui.overlay(surface_format)));
            }
            let _ = surface_format;
            (Box::new(backend) as Box<dyn ruffle_render::backend::RenderBackend>, render_api)
        };

        // 设备字体后端:系统字体 + 中文回退;并取软键盘标志(文本框聚焦时弹键盘)
        let ui = mole::MoleUiBackend::with_system_fonts();
        let kbd = ui.keyboard_flag();
        let mut builder = PlayerBuilder::new()
            .with_log(mole::game_log(ruffle_core::backend::log::NullLogBackend::new()))
            .with_boxed_renderer(renderer)
            .with_navigator(navigator)
            .with_ui(ui);
        match CpalAudioBackend::new(None) {
            Ok(audio) => builder = builder.with_audio(audio),
            Err(e) => tracing::warn!("无音频后端: {e}"),
        }
        builder = mole::apply_mole_settings(builder);
        // ★ 磁盘存储后端:不装的话 PlayerBuilder 默认用 MemoryStorageBackend(纯内存),
        //   Flash SharedObject(登录页“记住账号”等)进程一退就丢、重启不保存。
        //   指向各端可写且重启/更新保留的数据目录(iOS=沙盒 Library/Application Support)。
        builder = mole::attach_storage(builder);

        let player = builder.build();
        {
            let mut p = player.lock().expect("player lock");
            #[cfg(target_os = "ios")]
            p.set_gc_timing(std::env::var("MOLE_GC_TIMING").as_deref() != Ok("0"));
            p.set_viewport_dimensions(ViewportDimensions {
                width,
                height,
                scale_factor: window.scale_factor(),
            });
            mole::initialize_player(&mut p);
            // root SWF 用当前服务器的地址(与 navigator base / spoof 同源,见 core 的 server.rs)。
            p.fetch_root_movie(
                mole::server::selected().swf_url.to_string(),
                vec![],
                Box::new(|_| {}),
            );
        }
        (player, kbd, render_api)
    }

    /// 渲染统计串(桌面 [perf] 行与 iOS 日志共用),并把统计窗口清零:
    /// `render 均x/峰yms | 每帧 通道N(按来源) 拷贝段N 绘制N | 脏矩形 … | 烘焙 …`
    ///
    /// 通道 / 拷贝段 / 绘制是确定性指标,比毫秒稳定;Metal 上主线程渲染开销基本正比于前两个数。
    /// 通道来源:主舞台 / 混合层 / 缓存位图内容 / 滤镜 / 拷贝 / 清屏 / BitmapData.draw / 其它。
    /// 脏矩形:窗口内 整帧重画 / 局部重画 / 无变化 的帧数,局部帧平均的矩形数、脏区面积占比、
    /// 重画单元数 / 单元总数。
    fn perf_render_stats(&mut self) -> String {
        use std::sync::atomic::Ordering::Relaxed;
        let n = self.perf_render_n.max(1) as f64;
        let render_ms = self.perf_render_sum_us as f64 / 1000.0 / n;
        let render_max_ms = self.perf_render_max_us as f64 / 1000.0;
        // 经 wgpu 的重导出(wgpu::wgc)读 vendor/wgpu-core 的计数器:保证读的就是 wgpu 实际用的那份
        // wgpu-core。升级 wgpu 而忘了更新 vendor 时这里会编译失败,而不是补丁静默失效(审查指出)。
        let gpu_now = [
            wgpu::wgc::mole_stats::RENDER_PASSES.load(Relaxed),
            wgpu::wgc::mole_stats::COPY_SEGMENTS.load(Relaxed),
            wgpu::wgc::mole_stats::DRAWS.load(Relaxed),
            wgpu::wgc::mole_stats::FAST_PASSES.load(Relaxed),
        ];
        let gpu_last = self.perf_gpu_last;
        let per_frame = |i: usize| gpu_now[i].saturating_sub(gpu_last[i]) as f64 / n;
        let (passes, segments, draws) = (per_frame(0), per_frame(1), per_frame(2));
        // Metal 单命令缓冲快路径覆盖的通道占比(非 Metal 后端恒为 0)。
        let fast_pct = if passes > 0.0 {
            per_frame(3) / passes * 100.0
        } else {
            0.0
        };
        self.perf_gpu_last = gpu_now;

        let mut kinds = [0.0f64; ruffle_render::evict::PASS_KIND_COUNT];
        for (i, k) in kinds.iter_mut().enumerate() {
            let now = ruffle_render::evict::PASS_KINDS[i].load(Relaxed);
            *k = now.saturating_sub(self.perf_kind_last[i]) as f64 / n;
            self.perf_kind_last[i] = now;
        }
        let kinds = format!(
            "主{:.1} 混{:.1} 缓{:.1} 滤{:.1} 拷{:.1} 清{:.1} 位{:.1} 它{:.1}",
            kinds[0], kinds[1], kinds[2], kinds[3], kinds[4], kinds[5], kinds[6], kinds[7]
        );

        let mut dirty = [0usize; 7];
        for (i, d) in dirty.iter_mut().enumerate() {
            let now = ruffle_render::evict::DIRTY_STATS[i].load(Relaxed);
            *d = now.saturating_sub(self.perf_dirty_last[i]);
            self.perf_dirty_last[i] = now;
        }
        let dirty = if dirty[0] + dirty[1] + dirty[2] == 0 {
            "关".to_string()
        } else {
            let partial = (dirty[1] + dirty[2]).max(1) as f64;
            let frames = (dirty[0] + dirty[1] + dirty[2]) as f64;
            format!(
                "整{} 局{} 静{} 矩形{:.1} 面积{:.1}% 单元{:.0}/{:.0}",
                dirty[0],
                dirty[1],
                dirty[2],
                dirty[3] as f64 / partial,
                dirty[4] as f64 / partial / 10.0,
                dirty[5] as f64 / frames,
                dirty[6] as f64 / frames,
            )
        };
        // 缓存位图烘焙记忆:每帧 跳过(内容没变)/ 命中(拷贝)/ 真画 的条目数,窗口内新存入的条数。
        let mut memo = [0usize; 4];
        for (i, m) in memo.iter_mut().enumerate() {
            let now = ruffle_render::evict::CAB_MEMO_STATS[i].load(Relaxed);
            *m = now.saturating_sub(self.perf_memo_last[i]);
            self.perf_memo_last[i] = now;
        }
        // 复杂混合层按范围绘制:每帧层数 / 裁到范围内的平均面积占比 / 内容为空跳过的层数。
        let mut blend = [0usize; 4];
        for (i, v) in blend.iter_mut().enumerate() {
            let now = ruffle_render::evict::BLEND_BOUNDS_STATS[i].load(Relaxed);
            *v = now.saturating_sub(self.perf_blend_last[i]);
            self.perf_blend_last[i] = now;
        }
        let mut blend_text = if blend[0] == 0 {
            "无".to_string()
        } else {
            format!(
                "{:.1}层/帧 裁{:.0}% 均面积{:.1}% 空跳{:.1}",
                blend[0] as f64 / n,
                blend[1] as f64 * 100.0 / blend[0] as f64,
                blend[2] as f64 / 10.0 / blend[1].max(1) as f64,
                blend[3] as f64 / n
            )
        };
        // 缓存目标空纹理复用(窗口合计):取回 / 新建 / 丢弃。
        let mut empty = [0usize; 4];
        for (i, v) in empty.iter_mut().enumerate() {
            let now = ruffle_render::evict::EMPTY_REUSE_STATS[i].load(Relaxed);
            *v = now.saturating_sub(self.perf_empty_last[i]);
            self.perf_empty_last[i] = now;
        }
        if empty[0] + empty[1] > 0 {
            blend_text.push_str(&format!(" | 空纹理 复用{}/新建{}/丢{}", empty[0], empty[1], empty[3]));
        }
        let memo = format!(
            "跳{:.1} 拷{:.1} 画{:.1} 存{}",
            memo[0] as f64 / n,
            memo[1] as f64 / n,
            memo[2] as f64 / n,
            memo[3]
        );
        // 形状细分与位图解码(窗口内合计,突发性的,不按帧平均):定义期真细分 / 惰性跳过 + 定义期耗时,
        // 渲染期按缩放细分 + 耗时(含其中的位图解码),库位图解码张数 + 耗时。
        let mut shape = [0usize; 8];
        for (i, v) in shape.iter_mut().enumerate() {
            let now = if i < 6 {
                ruffle_render::evict::SHAPE_STATS[i].load(Relaxed)
            } else {
                ruffle_render::evict::BITMAP_DECODE_STATS[i - 6].load(Relaxed)
            };
            *v = now.saturating_sub(self.perf_shape_last[i]);
            self.perf_shape_last[i] = now;
        }
        let ms = |us: usize| us as f64 / 1000.0;
        let mut shape_text = format!(
            "定义 细{}/跳{} {:.1}ms 渲染细分{} {:.1}ms 解码{}张 {:.1}ms",
            shape[0],
            shape[1],
            ms(shape[4]),
            shape[2],
            ms(shape[5]),
            shape[6],
            ms(shape[7])
        );
        if shape[3] > 0 {
            shape_text.push_str(&format!(" ⚠自检不一致{}", shape[3]));
        }
        // 位图后台预解码:安排 / 直接取到 / 等后台解完 / 主线程收回自解 / 过期 / 超预算,等待耗时。
        let mut pre = [0usize; 8];
        for (i, v) in pre.iter_mut().enumerate() {
            let now = ruffle_render::evict::PREDECODE_STATS[i].load(Relaxed);
            *v = now.saturating_sub(self.perf_predecode_last[i]);
            self.perf_predecode_last[i] = now;
        }
        if pre.iter().any(|&v| v > 0) {
            shape_text.push_str(&format!(
                " 预解 排{}/取{}/等{} {:.1}ms/自解{}/过期{}/超额{}",
                pre[0],
                pre[1],
                pre[2],
                ms(pre[6]),
                pre[3],
                pre[4],
                pre[5]
            ));
            if pre[7] > 0 {
                shape_text.push_str(&format!(" ⚠预解自检不一致{}", pre[7]));
            }
        }
        // 逻辑帧:每秒耗在 tick 上的毫秒数(=主线程被脚本/时间轴占用的比例 ×1000)与单次最大值。
        let window_s = self.perf_tick_window.elapsed().as_secs_f64().max(0.001);
        let logic = format!(
            "占用{:.1}ms/秒 峰{:.1}ms",
            self.perf_tick_sum_us as f64 / 1000.0 / window_s,
            self.perf_tick_max_us as f64 / 1000.0
        );
        // 每帧分段(平均 ms):取画布(等系统交出可画的画面,偏大 = GPU 跟不上)/ 录制命令 / 提交+上屏。
        let mut ft = [0u64; 4];
        for (i, v) in ft.iter_mut().enumerate() {
            let now = ruffle_render::evict::FRAME_TIMING[i].load(Relaxed);
            *v = now.saturating_sub(self.perf_frame_last[i]);
            self.perf_frame_last[i] = now;
        }
        let per = |us: u64| us as f64 / 1000.0 / ft[0].max(1) as f64;
        let segments_text = format!(
            "取画布{:.2} 录制{:.2} 提交{:.2}ms",
            per(ft[1]),
            per(ft[2]),
            per(ft[3])
        );
        self.perf_tick_sum_us = 0;
        self.perf_tick_max_us = 0;
        self.perf_tick_window = Instant::now();
        self.perf_render_sum_us = 0;
        self.perf_render_n = 0;
        self.perf_render_max_us = 0;
        format!(
            "render 均{render_ms:>5.2}/峰{render_max_ms:>5.2}ms | 每帧 通道{passes:>5.1}({kinds}) 拷贝段{segments:>5.1} 绘制{draws:>6.1} 快路径{fast_pct:>3.0}% | 脏矩形 {dirty} | 烘焙 {memo} | 混合层 {blend_text} | 形状 {shape_text} | 逻辑 {logic} | 帧分段 {segments_text}"
        )
    }

    fn with_player<R>(&self, f: impl FnOnce(&mut Player) -> R) -> Option<R> {
        let player = self.player.as_ref()?;
        let mut guard = player.lock().expect("player lock");
        Some(f(&mut guard))
    }

    /// 绘制当前帧:先同步真实绘制尺寸(旋转/布局变化可能不发干净 Resized),再 render。
    /// 桌面在 about_to_wait 里 tick 后直接调本方法(同轮直渲,省一次 run-loop 往返延迟);
    /// iOS 仍走 request_redraw → RedrawRequested 调本方法(平台约束:必须在 RedrawRequested 绘制)。
    fn redraw_now(&mut self) {
        let mut size_changed = false;
        if let Some(w) = &self.window {
            let (width, height) = render_dims(w);
            let scale = w.scale_factor();
            if (width, height) != self.viewport && width > 0 && height > 0 {
                #[cfg(target_os = "ios")]
                ios_scene::refresh_system_bars(w);
                self.viewport = (width, height);
                size_changed = true;
                let inner = w.inner_size();
                tracing::info!(
                    "viewport 同步 render={}x{} (inner={}x{}) scale={}",
                    width,
                    height,
                    inner.width,
                    inner.height,
                    scale
                );
                self.with_player(|p| {
                    p.set_viewport_dimensions(ViewportDimensions {
                        width,
                        height,
                        scale_factor: scale,
                    })
                });
            }
        }
        if size_changed {
            self.relayout_overlays();
        }
        let _rt = Instant::now();
        self.with_player(|p| p.render());
        self.last_render_us = _rt.elapsed().as_micros();
        #[cfg(all(target_os = "ios", target_abi = "sim"))]
        if let Some(gap) = &mut self.frame_gap
            && let Some(s) = gap.submit(Instant::now(), Duration::from_micros(self.last_render_us as u64))
        {
            tracing::info!(
                "[提交间隔] 总计 {}us 逻辑 {}us 绘制 {}us 主线程任务 {}次/{}us 最长 {}us 宿主更新其余 {}us 未覆盖 {}us",
                s.interval.as_micros(), s.logic.as_micros(), s.render.as_micros(),
                s.task_count, s.tasks.as_micros(), s.longest_task.as_micros(),
                s.host.as_micros(), s.other.as_micros()
            );
        }
        #[cfg(target_os = "ios")]
        if interp_enabled() && interp_budget_enabled() {
            self.display_clock.observe_render(self.last_render_us);
        }
        self.perf_render_sum_us += self.last_render_us;
        self.perf_render_n += 1;
        self.perf_render_max_us = self.perf_render_max_us.max(self.last_render_us);
        #[cfg(not(target_os = "ios"))]
        {
            // 延迟测量:输入(点击/按键)→ 本帧提交的客户端管线耗时。
            // 不含 present(Immediate ≈0-8ms)与服务器往返(走路确认等,另测 RTT)。
            if let Some(t0) = self.pending_input.take() {
                let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let render_ms = self.last_render_us as f64 / 1000.0;
                tracing::info!("[延迟] 输入→本帧提交 {total_ms:.1}ms(渲染占 {render_ms:.1}ms)");
            }
        }
        self.frames += 1;
    }

    /// 按当前窗口尺寸重新布局 iOS 原生叠层(虚拟手柄、文本工具条)。
    ///
    /// 必须在**每次屏幕尺寸变化**时调用:折叠屏合上/展开(iPhone Duo 内外屏切换)、旋转、
    /// 分屏。之前手柄只在启动时布局一次,尺寸一变按钮和命中区就停在旧屏幕的坐标上。
    #[cfg(target_os = "ios")]
    fn relayout_overlays(&mut self) {
        let Some(w) = self.window.clone() else { return };
        let scale = w.scale_factor();
        let (w_px, h_px) = surface_dims(&w);
        let (sw, sh) = (w_px as f64 / scale, h_px as f64 / scale);
        if !self.gamepad_touches.is_empty() {
            let before = self.held_gamepad_keys();
            self.gamepad_touches.values_mut().for_each(|t| *t = GamepadTouch::Swallow);
            self.emit_gamepad_changes(&before);
        }
        let safe = safe_insets(&w);
        if let Some(gp) = self.gamepad.as_mut() {
            let (force_overlay, opacity) = self.pad_prefs;
            let mode = gp.layout(sw, sh, scale, safe, force_overlay, opacity);
            gp.set_covered(self.kbd_on || self.settings_ui.as_ref().is_some_and(|ui| ui.open));
            let rect = gp.stage;
            if let Some(ui) = self.settings_ui.as_mut()
                && ui.native_gear != rect.is_some()
            {
                ui.native_gear = rect.is_some();
                self.settings_ui_dirty = true;
            }
            let hud = gp.hud;
            self.with_player(|p| {
                p.set_stage_content_rect(rect);
                p.set_mole_hud(hud);
                p.set_mole_world_edges(
                    hud.is_some() && std::env::var("MOLE_WORLD_EDGES").as_deref() != Ok("0"),
                );
            });
            tracing::info!(
                "叠层重排:{sw:.0}x{sh:.0}pt 安全区 左{:.0}右{:.0}下{:.0} → 手柄{mode:?} 取景{rect:?}",
                safe.left,
                safe.right,
                safe.bottom
            );
        }
        if self.kbd_on {
            if let Some(tb) = self.textbar.as_mut() {
                tb.layout(sw, scale);
            }
        }
    }

    #[cfg(not(target_os = "ios"))]
    fn relayout_overlays(&mut self) {}

    /// 任务足迹、设备分配与堆分配口径不同，分别观测。每次只读一次任务信息。
    fn log_mem_breakdown(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        let mb = |bytes: u64| bytes / (1024 * 1024);
        let ev = &ruffle_render::evict::GPU_GAUGES;
        let Some(mole::mem::VmSample {
            footprint: foot,
            resident,
            internal,
            compressed,
            reusable,
        }) = mole::mem::vm_sample() else {
            tracing::info!("[内存分类] 系统任务用量不可用");
            return;
        };
        let gpu = gpu_allocated_mb()
            .filter(|&v| v > 0)
            .map_or_else(|| "未知".to_owned(), |v| v.to_string());
        let heap = mole::mem::malloc_in_use_mb();
        let lib_bitmaps = mb(ruffle_render::evict::RESIDENT_BYTES.load(Relaxed));
        let lib_count = ruffle_render::evict::RESIDENT_TEXTURES.load(Relaxed);
        let mesh_count = ruffle_render::evict::MESH_LIVE[0].load(Relaxed);
        let mesh = mb(ruffle_render::evict::MESH_LIVE[1].load(Relaxed));
        let cab = mb(ruffle_render::evict::EMPTY_LIVE_BYTES.load(Relaxed));
        let movies = ruffle_core::tag_utils::LIVE_MOVIES[0].load(Relaxed);
        let movie_mb = mb(ruffle_core::tag_utils::LIVE_MOVIES[1].load(Relaxed) as u64);
        let (gc_objects, gc_bytes, libraries, pixels) = self
            .with_player(|p| {
                let (count, bytes) = p.gc_stats();
                (count, bytes, p.library_movie_count(), p.tracked_bitmap_bytes())
            })
            .unwrap_or_default();
        tracing::info!(
            "[内存分类] 足迹 {foot}MB | 常驻 {resident} 内部 {internal} 压缩 {compressed} 可复用 {reusable} | GPU {gpu} 堆 {heap} | GPU 内:库位图 {lib_bitmaps}({lib_count}张) 缓存位图 {cab} 网格 {mesh}({mesh_count}个) 离屏池闲置 {} 复用池 {} 烘焙 {} 脏矩形 {} | 堆内:GC {}MB({gc_objects}个对象) 影片 {movies}个/{movie_mb}MB 库 {libraries}个 动态位图字节 {pixels:?}",
            mb(ev[0].load(Relaxed)),
            mb(ev[1].load(Relaxed)),
            mb(ev[2].load(Relaxed)),
            mb(ev[3].load(Relaxed)),
            mb(gc_bytes as u64),
        );
    }

    /// 钳制交给引擎的时间差。原样交会出问题:从后台回来、休眠唤醒、Windows 拖窗口卡住
    /// 事件循环之后,第一帧的时间差就是整段停顿,引擎会一口气补跑最多 5 帧、定时器连发
    /// 最多 10 次,游戏发出的包时间戳跳变,服务器可能因此踢线(参考 mole-flash-android 1.1.0
    /// 的根因分析)。规则同对方:刚从后台回来或超过 800ms 只推进一帧;250~800ms 截到 250ms;
    /// 平时与真实时间 1:1。`MOLE_DT_CLAMP=0` 关闭(对照用)。
    fn clamp_tick_dt(&mut self, raw_ms: f64) -> f64 {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ENABLED.get_or_init(|| std::env::var("MOLE_DT_CLAMP").as_deref() != Ok("0")) {
            return raw_ms;
        }
        let frame_ms = self
            .with_player(|p| 1000.0 / p.frame_rate().max(1.0))
            .unwrap_or(1000.0 / 24.0);
        let resumed = std::mem::take(&mut self.resume_pending);
        let dt = if resumed || raw_ms > 800.0 {
            raw_ms.min(frame_ms)
        } else {
            raw_ms.min(250.0)
        };
        if dt < raw_ms {
            self.dt_clamped.0 += 1;
            self.dt_clamped.1 += raw_ms - dt;
            if resumed || self.last_dt_clamp_log.elapsed() >= Duration::from_secs(8) {
                tracing::info!(
                    "时间差钳制:{raw_ms:.0}ms → {dt:.0}ms{}(累计 {} 次、丢弃 {:.1} 秒)",
                    if resumed { "(刚从后台回来)" } else { "" },
                    self.dt_clamped.0,
                    self.dt_clamped.1 / 1000.0
                );
                self.last_dt_clamp_log = Instant::now();
            }
        }
        dt
    }

    #[cfg(target_os = "ios")]
    fn cancel_game_touch(&mut self) {
        if let Some(phase) = self.game_touch.cancel() {
            self.with_player(|p| pointer::touch(p, phase, 0., 0.));
        }
    }

    /// 补发抬起所有按住的输入(键盘键、iOS 虚拟手柄键),用于失焦和进后台:
    /// 抬起事件此时会被别处收走,不补发就会卡键(人物一直走)。
    fn release_all_inputs(&mut self, reason: &str) {
        #[cfg(target_os = "ios")]
        self.cancel_game_touch();
        #[cfg_attr(not(target_os = "ios"), allow(unused_mut))]
        let mut keys: Vec<_> = self.keys_held.drain().collect();
        #[cfg(target_os = "ios")]
        {
            keys.extend(
                self.held_gamepad_keys()
                    .into_iter()
                    .map(keymap::gamepad_key_descriptor),
            );
            self.gamepad_touches.clear();
            if let Some(gp) = &self.gamepad {
                gp.show_pressed(&[]);
            }
        }
        if keys.is_empty() {
            return;
        }
        let n = keys.len();
        self.with_player(|p| {
            for key in keys {
                p.handle_event(PlayerEvent::KeyUp { key });
            }
        });
        tracing::info!("{reason}:补发 {n} 个按键抬起(防卡键)");
    }

    /// 所有手指当前按住的虚拟手柄键(去重:两根手指按同一个键只算一个)。
    #[cfg(target_os = "ios")]
    fn held_gamepad_keys(&self) -> Vec<keymap::GamepadKey> {
        let mut keys: Vec<keymap::GamepadKey> = Vec::new();
        for t in self.gamepad_touches.values() {
            for k in t.keys() {
                if !keys.contains(&k) {
                    keys.push(k);
                }
            }
        }
        keys
    }

    /// 对比变化前后按住的键,只给新按下的发 KeyDown、松开的发 KeyUp
    /// (另一根手指还按着同一个键时不发抬起,角色不会中途停下)。
    #[cfg(target_os = "ios")]
    fn emit_gamepad_changes(&mut self, before: &[keymap::GamepadKey]) {
        let after = self.held_gamepad_keys();
        let ups: Vec<_> = before.iter().filter(|k| !after.contains(k)).copied().collect();
        let downs: Vec<_> = after.iter().filter(|k| !before.contains(k)).copied().collect();
        if ups.is_empty() && downs.is_empty() {
            return;
        }
        if let Some(gp) = &self.gamepad {
            gp.show_pressed(&after);
        }
        self.with_player(|p| {
            for k in ups {
                p.handle_event(PlayerEvent::KeyUp { key: keymap::gamepad_key_descriptor(k) });
            }
            for k in downs {
                p.handle_event(PlayerEvent::KeyDown { key: keymap::gamepad_key_descriptor(k) });
            }
        });
    }

    /// 运行一帧设置浮层并执行它发出的动作。返回本轮是否需要出帧。
    #[cfg(not(target_os = "android"))]
    fn settings_ui_frame(&mut self) -> bool {
        let Some(window) = self.window.clone() else {
            return false;
        };
        let Some(ui) = self.settings_ui.as_mut() else {
            return false;
        };
        let active = ui.wants_redraw();
        if !active && !self.settings_ui_dirty {
            return false;
        }
        self.settings_ui_dirty = false;
        let safe = safe_insets(&window);
        ui.run(&window, render_scale(), safe);
        #[cfg(target_os = "ios")]
        if let Some(gp) = &self.gamepad {
            gp.set_covered(ui.open || self.kbd_on);
        }
        if !ui.open && active {
            // 刚关闭:再运行一帧(只剩齿轮)把面板擦掉。
            self.settings_ui_dirty = true;
        }
        for action in ui.take_actions() {
            match action {
                settings_ui::Action::SetQuality(q) => {
                    let quality = match q.as_str() {
                        "low" => StageQuality::Low,
                        "medium" => StageQuality::Medium,
                        "high" => StageQuality::High,
                        _ => StageQuality::High8x8,
                    };
                    self.with_player(|p| p.set_quality(quality));
                    tracing::info!("设置:画质切到 {q}");
                }
                settings_ui::Action::Reclaim => self.reclaim_memory("设置界面"),
                settings_ui::Action::Restart => self.restart_app(),
                settings_ui::Action::Pad { force_overlay, opacity } => {
                    self.pad_prefs = (force_overlay, opacity);
                    self.relayout_overlays();
                }
            }
        }
        true
    }

    /// 重启游戏(设置已保存)。先释放播放器(Player 释放时把存档写盘),桌面再拉起一个新进程;
    /// iOS 不允许应用自己重新打开,退出后由玩家点图标重开(设置已保存,重开即生效)。
    #[cfg(not(target_os = "android"))]
    fn restart_app(&mut self) {
        tracing::info!("设置:保存并重启游戏");
        self.player = None;
        #[cfg(not(target_os = "ios"))]
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe)
                .args(std::env::args_os().skip(1))
                .spawn();
        }
        std::process::exit(0);
    }

    /// 仅在用户明确选择返回登录页后销毁会话。保留窗口和渲染设备，不复用旧影片、连接或输入。
    #[cfg(target_os = "ios")]
    fn return_to_login(&mut self) {
        let Some(window) = self.window.clone() else { return };
        self.release_all_inputs("返回登录页");
        let Some(old) = self.player.take() else { return };
        let renderer = {
            let mut player = old.lock().expect("player lock");
            player.set_is_playing(false);
            player.take_renderer_for_restart()
        };
        drop(old);
        if self.kbd_on {
            window.set_ime_allowed(false);
            if let Some(tb) = self.textbar.as_mut() {
                tb.set_visible(false);
            }
        }
        self.kbd_on = false;
        self.native_login = false;
        mole::paste_bridge::clear();
        self.kbd = None;
        self.disconnect = Default::default();
        self.root_retry = Default::default();
        mole::ROOT_LOAD_FAILED.store(false, Ordering::Relaxed);
        self.display_clock = Default::default();
        let (player, keyboard, _) = self.build_player(window.clone(), Some(renderer));
        self.player = Some(player);
        self.kbd = Some(keyboard);
        self.frames = 0;
        self.last_hud_frames = 0;
        self.last_tick = Instant::now();
        self.last_pool_trim = self.last_tick;
        self.relayout_overlays();
        self.settings_ui_dirty = true;
        window.request_redraw();
        tracing::info!("已释放断线会话，重新载入登录页");
    }

    /// 在内存告警、余量不足或退到后台时回收不可达对象、重置离屏池并请求分配器归还空闲页。
    /// 释放的逻辑字节、实际归还量与任务足迹降幅可能不同。
    fn reclaim_memory(&mut self, reason: &str) {
        let Some(w) = self.window.clone() else { return };
        let before = mole::mem::footprint_mb().unwrap_or(0);
        mole::cache::clear_hot_maps();
        self.with_player(|p| {
            p.force_gc();
            // 后台不重新配置 Metal 表面，也不重算舞台坐标。由实际尺寸变更触发重排。
            #[cfg(target_os = "ios")]
            if std::env::var("MOLE_PRESSURE_CACHE").as_deref() != Ok("0")
                && let Some(renderer) = <dyn std::any::Any>::downcast_mut::<
                    WgpuRenderBackend<ruffle_render_wgpu::target::SwapChainTarget>,
                >(p.renderer_mut())
            {
                renderer.release_render_caches();
                return;
            }
            let (width, height) = render_dims(&w);
            let scale_factor = w.scale_factor();
            p.set_viewport_dimensions(ViewportDimensions {
                width,
                height,
                scale_factor,
            });
        });
        let released_mb = mole::mem::relieve_malloc_pressure() / (1024 * 1024);
        self.last_pool_trim = Instant::now();
        let after = mole::mem::footprint_mb().unwrap_or(0);
        tracing::warn!(
            "[内存回收/{reason}] 足迹 {before}→{after}MB(Δ{}MB,malloc 归还 {released_mb}MB)",
            before as i64 - after as i64
        );
    }

    /// iOS 内存观测 + 自适应守卫 + 刷新调试 HUD(时间驱动,在 about_to_wait 每 ~0.5s 调一次)。
    /// `since` = 距上次调用的间隔,用于算实时 FPS(渲染帧数差 / 间隔)。
    /// 守卫:余量跌破 SOFT/URGENT 阈值就主动重置纹理池(TexturePool::new()
    /// 释放累积的 ~1GB 池纹理),把进程锁在墙下。
    #[cfg(target_os = "ios")]
    fn mem_hud_tick(&mut self, since: Duration) {
        let avail = mole::mem::available_mb().unwrap_or(0);
        let foot = mole::mem::footprint_mb().unwrap_or(0);
        let total = mole::mem::total_ram_mb();

        // 实时 FPS:这段时间真正渲染的帧数 / 间隔(锁帧后挂机近 0、有动画约 24-30)。
        let dframes = self.frames.saturating_sub(self.last_hud_frames);
        self.last_hud_frames = self.frames;
        let fps = if since.as_secs_f64() > 0.0 {
            (dframes as f64 / since.as_secs_f64()).round() as u32
        } else {
            0
        };

        // 两路 churn 速率(MB/s):分清是离屏池 还是 create_empty(cacheAsBitmap 目标)在每帧重建。
        use std::sync::atomic::Ordering::Relaxed;
        let dt = since.as_secs_f64().max(0.001);
        let off_now = ruffle_render::evict::OFFSCREEN_BYTES.load(Relaxed);
        let pool_mb_s =
            (off_now.saturating_sub(self.last_offscreen)) as f64 / dt / (1024.0 * 1024.0);
        self.last_offscreen = off_now;
        let empty_now = ruffle_render::evict::EMPTY_BYTES.load(Relaxed);
        let empty_mb_s =
            (empty_now.saturating_sub(self.last_empty)) as f64 / dt / (1024.0 * 1024.0);
        self.last_empty = empty_now;
        tracing::info!(
            "[mem] 软件 {foot}MB | 池churn {pool_mb_s:.0} | emptychurn {empty_mb_s:.0} MB/s | 余量 {avail}MB"
        );
        // 与桌面同款的渲染统计(约每 2 秒一行)。用户在手机上玩的时候,从电脑读设备控制台
        // 就能拿到游戏内各场景的通道数 / 来源 / 脏矩形命中情况。
        // 按墙钟每 ~2 秒一行;FPS 与渲染统计用同一个窗口(锁帧挂机时帧数很少,按帧数凑会跨很久)。
        let window = self.perf_window_start.elapsed();
        if window >= Duration::from_secs(2) && self.perf_render_n > 0 {
            let window_fps = self.perf_render_n as f64 / window.as_secs_f64();
            let thermal = ios_debug_hud::thermal_state();
            let gc = match self.with_player(Player::take_gc_timing).flatten() {
                Some((calls, total, peak)) => format!(
                    "调用{calls} 总{:.2}ms 峰{:.2}ms",
                    total.as_secs_f64() * 1000.0, peak.as_secs_f64() * 1000.0
                ),
                None => "未计时".into(),
            };
            let render = self.perf_render_stats();
            self.perf_window_start = Instant::now();
            tracing::info!(
                "[perf] FPS {window_fps:>4.0} | {render} | 对冲 {} | 足迹 {foot}MB 余量 {avail}MB | 热状态 {thermal} | GC {gc}",
                mole::cache::hedge_summary()
            );
        }

        // 刷新 HUD 文本。
        if let Some(hud) = &self.hud {
            let text = format!(
                "FPS {fps}\n内存 软件{foot} / 系统{total} MB\n余量 {avail} MB  温度 {temp}\n渲染 {api}\n池churn {pool_mb_s:.0} empty {empty_mb_s:.0} MB/s\n网络 {net}   内核 {rev}",
                temp = ios_debug_hud::thermal_state(),
                api = self.render_api,
                net = ios_debug_hud::network_status(),
                rev = RUFFLE_REV,
            );
            hud.set_text(&text);
        }

        // 自适应内存守卫:余量低 → ①force_gc 打通死场景释放链(AVM2 BitmapData 解码位图/
        //   MovieClip→Arc<SwfMovie>→movie_library→位图句柄/网格,全靠 GC 收走才释放,而默认
        //   起搏看不见位图字节几乎不收——这正是"越玩越大"的主因)②再重置纹理池。
        // 大加载预清:navigator 一见 .swf 请求(切场景/魔灵小游戏)就置位 PENDING_BIG_LOAD_TRIM,
        //   这里抢在资源解码落地前先催收腾余量,防"高水位 + 加载尖峰"瞬间越过 Jetsam 墙。
        // ★标志不能无条件消费★:老代码 swap(false) 后若被 3s 节流拦下,这次大加载信号就【永久丢失】,
        //   等于该场景切换完全没做预清。改为"决定要用才消费,被节流则留给下一 tick"。
        let big_load = mole::PENDING_BIG_LOAD_TRIM.load(Relaxed);
        let gap = self.last_pool_trim.elapsed().as_secs();

        // ★avail 兜底★:os_proc_available_memory 返回 0(不可用/不支持)时,老代码 `if avail > 0`
        //   会让整个守卫【静默停摆】——最需要保护的老设备/异常环境反而完全没保护。
        //   这里退化成按足迹绝对值判断(墙最低的机型 ~3.4GB,留足安全边际)。
        const FOOT_HIGH_MB: u64 = 2200; // 无余量信息时的高水位
        let (urgent, low_water, preload_water) = if avail > 0 {
            (
                avail < MEM_URGENT_MB,
                avail < MEM_SOFT_FLOOR_MB,
                avail < MEM_PRELOAD_TRIM_MB,
            )
        } else {
            (
                foot > FOOT_HIGH_MB + 600,
                foot > FOOT_HIGH_MB,
                foot > FOOT_HIGH_MB.saturating_sub(600),
            )
        };

        let min_gap = if urgent { 2 } else { 6 };
        let low = low_water && gap >= min_gap;
        let preload = big_load && preload_water && gap >= 3;
        if low || preload {
            if preload {
                mole::PENDING_BIG_LOAD_TRIM.store(false, Relaxed); // 真正用掉才清
            }
            let reason = if urgent {
                "急"
            } else if preload && !low {
                "大加载预清"
            } else {
                "水位"
            };
            self.reclaim_memory(&format!("{reason}/余量{avail}MB"));
        }

        // Phase 2-A 实验:逐出库位图,从 console 内存曲线判断"清句柄"是否真省内存。
        // 软件足迹随逐出回落=清句柄有效(符号为主,A 够);常驻掉但软件不掉=纹理被缓存 Mesh 的
        // TextureView 钉住(shape填充为主,需 Phase B)。逐出调稀到 15s 以降发热(每次逐出都触发重解码)。
        if ruffle_render::evict::evict_enabled() {
            let res_mb = ruffle_render::evict::RESIDENT_BYTES.load(Relaxed) / (1024 * 1024);
            // 每 tick(~0.5s)打内存曲线,我从 console 读逐出前后软件足迹变化。
            tracing::info!("[mem] 软件 {foot}MB | 常驻 {res_mb}MB | 余量 {avail}MB");
            if self.last_evict_run.elapsed().as_secs() >= 15 {
                self.last_evict_run = Instant::now();
                let n = self.with_player(|p| p.evict_bitmap_handles()).unwrap_or(0);
                ruffle_render::evict::EVICTIONS_TOTAL.fetch_add(n as u64, Relaxed);
                tracing::warn!("[逐出] {n} 张(此刻软件 {foot}MB)→ 看后续 [mem] 软件跌不跌");
            }
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        // UIKit 和 winit 可能分别通知前台切换。只接受已激活的窗口场景，每次只恢复一次。
        #[cfg(target_os = "ios")]
        {
            if !ios_scene::begin_resume() {
                return;
            }
            #[cfg(all(target_os = "ios", target_abi = "sim"))]
            {
                self.frame_gap = (std::env::var("MOLE_SIM_WATCH").as_deref() == Ok("1"))
                    .then(Default::default);
            }
            tracing::info!("iOS 场景激活");
            if let Some(window) = &self.window {
                ios_scene::attach(window).expect("恢复 iOS 窗口失败");
                window.request_redraw();
                el.set_control_flow(ControlFlow::Poll);
            }
        }
        if self.window.is_some() {
            return;
        }
        enter_runtime!(self);
        // ★ inner_size 只在桌面设。winit iOS 会把 inner_size 当成 UIView/UIWindow 的固定 frame
        //   (winit ios window.rs:510),设成 960x560 会让 view 不铺满全屏 → winit 上报的 viewport
        //   偏小且与真实屏幕/drawable 不一致 → Ruffle 的 ShowAll 基于错误视口计算 → 画面溢出、
        //   左右被裁、按钮点不到(实测现象)。iOS 不设 inner_size,让 winit 用全屏 screen_bounds。
        let attrs = Window::default_attributes().with_title(mole::window_title());
        #[cfg(not(target_os = "ios"))]
        let attrs = attrs.with_inner_size(LogicalSize::new(mole::STAGE_WIDTH, mole::STAGE_HEIGHT));
        // 桌面:上次的窗口大小与位置、最小尺寸、启动全屏(设置项)。
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        let attrs = window_state::apply(attrs, el);
        // ★ iOS 强制横屏:摩尔庄园是 960x560 横屏游戏,但 winit 默认 valid_orientations =
        //   LandscapeAndPortrait,会让 view controller 的 supportedInterfaceOrientations 允许竖屏,
        //   于是 app 停在竖屏、横屏内容被旋转 90° 塞进竖屏窗口。设成 Landscape 让它只报横屏,
        //   iOS 启动即旋转到横屏;顺带隐藏 home indicator 做全屏。
        #[cfg(target_os = "ios")]
        let attrs = {
            use winit::platform::ios::{ValidOrientations, WindowAttributesExtIOS};
            attrs
                .with_valid_orientations(ValidOrientations::Landscape)
                .with_prefers_status_bar_hidden(true)
                .with_prefers_home_indicator_hidden(true)
        };
        let window = Arc::new(el.create_window(attrs).expect("创建窗口失败"));
        #[cfg(target_os = "ios")]
        ios_scene::attach(&window).expect("绑定 iOS 窗口失败");
        // 软键盘/IME 不在这里无条件开启;改由文本框聚焦时(MoleUiBackend 标志)按需 set_ime_allowed,
        // 这样 iOS 不会一进来就弹软键盘,桌面 CJK 输入也只在需要时启用。
        let sz = window.inner_size();
        tracing::info!(
            "resumed: 窗口 {}x{} scale={}",
            sz.width,
            sz.height,
            window.scale_factor()
        );
        #[cfg(not(target_os = "android"))]
        {
            self.settings_ui = Some(settings_ui::SettingsUi::new(&window));
        }
        let (player, kbd, render_api) = self.build_player(window.clone(), None);
        self.render_api = render_api;
        window.request_redraw();
        // iOS:创建纯触摸复制/粘贴工具条(挂到 UIView,初始隐藏)+ 可选调试面板
        #[cfg(target_os = "ios")]
        {
            self.gamepad = ios_gamepad::GamePad::new(&window);
            self.textbar = ios_textbar::TextBar::new(&window);
            if self.textbar.is_some() {
                tracing::info!("iOS 文本工具条已创建");
            } else {
                tracing::warn!("iOS 文本工具条创建失败");
            }
            // 性能采样和内存守卫独立运行。仅按需创建会遮挡游戏的诊断文字。
            if std::env::var("MOLE_IOS_HUD").as_deref() == Ok("1") {
                self.hud = ios_debug_hud::DebugHud::new(&window);
                if self.hud.is_none() {
                    tracing::warn!("iOS 调试面板创建失败");
                }
            }
            // Phase 2-A 实验:开启定期逐出,观测真实 footprint 是否随常驻回落。
            ruffle_render::evict::set_evict(IOS_EVICT_EXPERIMENT);
            if self.gamepad.is_some() {
                tracing::info!("iOS 虚拟手柄已创建");
            } else {
                tracing::warn!("iOS 虚拟手柄创建失败");
            }
        }
        self.window = Some(window);
        self.player = Some(player);
        self.relayout_overlays();
        self.kbd = Some(kbd);
        self.last_tick = Instant::now();
        // Poll:让 about_to_wait 持续触发去 request_redraw,
        // 渲染只在 RedrawRequested 里做(iOS 要求渲染在 RedrawRequested 阶段)。
        el.set_control_flow(ControlFlow::Poll);
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, event: UserEvent) {
        match event {
            #[cfg(target_os = "ios")]
            UserEvent::SceneChanged => {
                // 旧场景断开和新场景激活可能同时入队。先处理尚未执行的暂停，再恢复最新场景。
                self.suspended(_el);
                self.resumed(_el);
                return;
            }
            UserEvent::TaskPoll(runnable) => {
                enter_runtime!(self);
                #[cfg(all(target_os = "ios", target_abi = "sim"))]
                let task_start = self.frame_gap.as_ref().map(|_| Instant::now());
                runnable.run();
                #[cfg(all(target_os = "ios", target_abi = "sim"))]
                if let (Some(gap), Some(start)) = (&mut self.frame_gap, task_start) {
                    gap.task(start.elapsed());
                }
            }
        }
        // 异步任务(如 SWF 加载完成)后引导/维持 redraw 循环。
        //
        // ★加脏标门(2026-07-26)★:老代码在这里【无条件】request_redraw,而 RedrawRequested →
        // redraw_now() → p.render() 这条路上**没有任何脏标检查**(ruffle 的 `Player::render` 开头
        // 也不早退),于是每次异步唤醒都渲一整帧。
        // 代价集中在加载窗口:HTTP body 由 hyper 按 16-64KB 分片,每片唤醒一次执行器,
        // 单个资源 SWF(均值 ~456KB)= 7-30 轮唤醒;一次切场景 ~40 个资源 → 400-600 次额外全帧渲染
        // (桌面 1-4ms/帧、iOS 3-8ms/帧)= 白烧 0.4-4.8 秒主线程 + 同样多次 GPU 提交。
        // 这正是"切场景卡 + 发热"的一个机制性来源。
        //
        // 加门后完全不会漏帧:about_to_wait 在同一轮事件批之后必定执行,桌面在那里同轮直渲、
        // iOS 在那里按 needs_render 请求重绘。`frames == 0` 兜住 iOS 首帧引导(见下方原注释的顾虑)。
        if let Some(w) = &self.window {
            let dirty = self.with_player(|p| p.needs_render()).unwrap_or(false);
            if dirty || self.frames == 0 {
                w.request_redraw();
            }
        }
    }

    /// ★系统内存告警(iOS/Android)★
    ///
    /// winit 早就在收 `UIApplicationDidReceiveMemoryWarningNotification` 并派发
    /// `Event::MemoryWarning`(见 winit `platform_impl/ios/event_loop.rs`),但 `ApplicationHandler`
    /// 的默认实现是**空 no-op** —— 我们没实现它,等于这个信号一直被丢掉、0 次执行。
    ///
    /// 而本项目 JetsamEvent 实测死因正是 `per-process-limit`,iOS 在动手杀之前**必定先发这个告警**。
    /// 这是系统白送的、与我们主要死法直接对口的救命预警,接上成本极低。
    fn memory_warning(&mut self, _el: &ActiveEventLoop) {
        enter_runtime!(self);
        // 先判窗口存在:iOS 在真后台也可能投递告警,此时 set_viewport_dimensions 会去建 Metal 资源
        // (分配允许、提交命令不允许),reclaim_memory 内部已用 `let Some(w) = ...else return` 兜住。
        self.reclaim_memory("系统内存告警");
    }

    /// 进后台 / 失焦:主动交还内存。
    ///
    /// iOS 挑内存大户下手,后台驻留期间足迹越低越不容易被杀;而玩家切回来时本来就要重建画面,
    /// 此刻清池几乎无感(不像游戏中清池会有一帧停顿)。桌面最小化同理,顺带把长期占用降下来。
    /// 退出(含 Mac 的 ⌘Q,不一定先发 CloseRequested):记下窗口大小与位置。
    fn exiting(&mut self, _el: &ActiveEventLoop) {
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        if let Some(w) = &self.window {
            window_state::save(w);
        }
    }

    fn suspended(&mut self, _el: &ActiveEventLoop) {
        #[cfg(target_os = "ios")]
        {
            if !ios_scene::begin_suspend() {
                return;
            }
            #[cfg(all(target_os = "ios", target_abi = "sim"))]
            {
                self.frame_gap = None;
            }
            mole::paste_bridge::clear();
            tracing::info!("iOS 场景暂停");
        }
        enter_runtime!(self);
        tracing::info!("进入后台,主动回收内存");
        self.resume_pending = true;
        self.release_all_inputs("进后台");
        self.reclaim_memory("进后台");
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        enter_runtime!(self);
        #[cfg(target_os = "ios")]
        if self.native_login && matches!(event, WindowEvent::KeyboardInput { .. }
            | WindowEvent::Ime(_) | WindowEvent::Touch(_)) {
            return;
        }
        // 设置浮层先看:被它吃掉的输入不再交给游戏。
        #[cfg(not(target_os = "android"))]
        if let (Some(ui), Some(w)) = (self.settings_ui.as_mut(), self.window.clone()) {
            if matches!(event, WindowEvent::ScaleFactorChanged { .. })
                || (matches!(event, WindowEvent::Resized(_)) && ui.layout_changed(&w))
            {
                self.settings_ui_dirty = true;
            }
            let was_open = ui.open;
            if ui.on_window_event(&w, &event) {
                if was_open && !ui.open {
                    self.settings_ui_dirty = true;
                } else if !was_open && ui.open {
                    self.release_all_inputs("打开设置");
                }
                return;
            }
        }
        match event {
            WindowEvent::CloseRequested => {
                #[cfg(not(any(target_os = "ios", target_os = "android")))]
                if let Some(w) = &self.window {
                    window_state::save(w);
                }
                el.exit()
            }
            // 全屏切换:F11(Mac 上也可用系统的 ⌘⌃F / 绿色按钮)。
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            WindowEvent::KeyboardInput { event: ref key, .. }
                if key.state == ElementState::Pressed
                    && !key.repeat
                    && key.logical_key == winit::keyboard::Key::Named(winit::keyboard::NamedKey::F11) =>
            {
                if let Some(w) = &self.window {
                    window_state::toggle_fullscreen(w);
                }
            }
            WindowEvent::Resized(_size) => {
                // 忽略事件携带的 size(iOS 上可能是安全区/全屏不一致),统一用 render_dims(已降采样)。
                //
                // ★只在尺寸真的变了才处理★:winit iOS 在每次 layoutSubviews 都发 Resized,哪怕尺寸没变;
                //   而调试 HUD 每 0.5s 改一次 UILabel 文字就会触发一次布局 → 每 0.5s 一次假 Resized。
                //   老代码每次都 set_viewport_dimensions,等于每 0.5s 清空全部纹理池 + 重建交换链 +
                //   重算舞台矩阵(实测日志"叠层重排"每 0.5s 一条),白白毁掉渲染缓存、造成周期性卡顿。
                if let Some(w) = &self.window {
                    let (width, height) = render_dims(w);
                    if (width, height) == self.viewport {
                        return;
                    }
                    #[cfg(target_os = "ios")]
                    ios_scene::refresh_system_bars(w);
                    let scale = w.scale_factor();
                    let inner = w.inner_size();
                    self.viewport = (width, height);
                    tracing::info!(
                        "Resized: render={}x{} (inner={}x{}) scale={}",
                        width,
                        height,
                        inner.width,
                        inner.height,
                        scale
                    );
                    self.with_player(|p| {
                        p.set_viewport_dimensions(ViewportDimensions {
                            width,
                            height,
                            scale_factor: scale,
                        })
                    });
                    w.request_redraw();
                }
                self.relayout_overlays();
            }
            WindowEvent::RedrawRequested => {
                #[cfg(target_os = "ios")]
                if !ios_scene::active() {
                    return;
                }
                // OS 驱动的重绘(窗口暴露/尺寸变化),以及 iOS 的正常出帧路径。
                // 桌面的游戏帧已改在 about_to_wait 里同轮直渲(省一次往返),这里主要兜 OS 重绘。
                self.redraw_now();
            }
            WindowEvent::CursorEntered { .. } => {
                self.with_player(|p| p.set_mouse_in_stage(true));
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse_pos = position;
                self.with_player(|p| {
                    pointer::move_to(p, position.x * render_scale(), position.y * render_scale())
                });
            }
            WindowEvent::CursorLeft { .. } => {
                self.with_player(pointer::leave);
            }
            // ★ 触摸(iOS/Android):winit 在触屏上发 Touch 而非鼠标事件,
            //   这里把单指触摸翻译成鼠标:按下=移动到该点+按下,移动=拖动,抬起=移动到落点+松开。
            //   没有这段,手机上点任何东西都没反应。location 是物理像素,与 ViewportDimensions 一致。
            WindowEvent::Touch(Touch {
                phase,
                location,
                #[cfg(target_os = "ios")]
                id,
                ..
            }) => {
                let (x, y) = (location.x, location.y);
                self.mouse_pos = location;
                // iOS:先看是否点中纯触摸文本工具条(粘贴/复制/剪切/全选)。命中则发 TextControl
                // 并吞掉该次触摸(不当作游戏点击转发);只在按下时触发一次,Moved/Ended 一并吞掉。
                #[cfg(target_os = "ios")]
                let toolbar = self.textbar.as_ref().and_then(|tb| tb.hit_test(x, y));
                #[cfg(target_os = "ios")]
                if phase == TouchPhase::Started && let Some(action) = toolbar {
                    use ios_textbar::TextAction;
                    use ruffle_core::events::TextControlCode;
                    let (code, name) = match action {
                        TextAction::Done => {
                            self.with_player(|p| p.mutate_with_update_context(|ctx| {
                                let tracker = ctx.focus_tracker;
                                tracker.reset_focus(ctx);
                            }));
                            if let Some(w) = &self.window { w.set_ime_allowed(false); }
                            self.gamepad_touches.insert(id, GamepadTouch::Swallow);
                            return;
                        }
                        TextAction::Copy => (TextControlCode::Copy, "复制"),
                        TextAction::Cut => (TextControlCode::Cut, "剪切"),
                        TextAction::SelectAll => (TextControlCode::SelectAll, "全选"),
                    };
                    self.with_player(|p| p.handle_event(PlayerEvent::TextControl { code }));
                    tracing::info!("文本工具条:{name}");
                    return;
                }
                // iOS:虚拟手柄(方向键/空格/切换钮)。用全屏物理像素命中(与布局同坐标系)。
                // 按下命中方向/空格 → KeyDown 并记 id→键(按住持续走);抬起 → KeyUp。切换钮 → 显隐面板。
                // 命中(或正按住)的触摸一律吞掉,不转发为游戏点击。
                #[cfg(target_os = "ios")]
                {
                    let held = self.gamepad_touches.get(&id).copied();
                    let hit = if phase == TouchPhase::Started && !self.kbd_on {
                        self.gamepad.as_ref().and_then(|gp| gp.hit_test(x, y))
                    } else {
                        None
                    };
                    if held.is_some() || hit.is_some() {
                        let before = self.held_gamepad_keys();
                        match phase {
                            TouchPhase::Started => match hit {
                                Some(ios_gamepad::GamepadHit::Settings) => {
                                    self.cancel_game_touch();
                                    self.gamepad_touches.clear();
                                    if let Some(ui) = &mut self.settings_ui {
                                        ui.set_open(true);
                                        self.settings_ui_dirty = true;
                                    }
                                }
                                Some(ios_gamepad::GamepadHit::Toggle) => {
                                    if let Some(gp) = self.gamepad.as_mut() {
                                        gp.toggle();
                                        self.gamepad_touches.values_mut().for_each(|t| *t = GamepadTouch::Swallow);
                                        self.relayout_overlays();
                                    }
                                    self.gamepad_touches.insert(id, GamepadTouch::Swallow);
                                }
                                Some(ios_gamepad::GamepadHit::Key(k)) => {
                                    self.gamepad_touches.insert(id, GamepadTouch::Key(k));
                                }
                                Some(ios_gamepad::GamepadHit::DPad) => {
                                    if let Some(area) = self.gamepad.as_ref().map(|g| g.dpad_area()) {
                                        let dirs = pad_layout::dpad_dirs(x, y, area, [false; 4]);
                                        self.gamepad_touches.insert(id, GamepadTouch::DPad(dirs));
                                    }
                                }
                                None => {}
                            },
                            TouchPhase::Moved => {
                                // 十字区:按住滑动即换向 / 斜走;其余按住的键保持不变。
                                if let (Some(GamepadTouch::DPad(prev)), Some(area)) =
                                    (held, self.gamepad.as_ref().map(|g| g.dpad_area()))
                                {
                                    let dirs = pad_layout::dpad_dirs(x, y, area, prev);
                                    self.gamepad_touches.insert(id, GamepadTouch::DPad(dirs));
                                }
                            }
                            TouchPhase::Ended | TouchPhase::Cancelled => {
                                self.gamepad_touches.remove(&id);
                            }
                        }
                        self.emit_gamepad_changes(&before);
                        return;
                    }
                }
                #[cfg(target_os = "ios")]
                let Some(phase) = self.game_touch.route(id, phase, toolbar.is_some()) else {
                    return;
                };
                // 游戏用缩放后的坐标:viewport 已 ×render_scale(),触摸(全屏物理像素)也必须同比缩,
                // 否则触摸空间(全屏)≠ viewport(缩小)→ 又触摸偏移。工具条命中已在上面用全屏坐标判过。
                let (x, y) = (x * render_scale(), y * render_scale());
                self.with_player(|p| pointer::touch(p, phase, x, y));
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let btn = match button {
                    MouseButton::Left => RuffleButton::Left,
                    MouseButton::Right => RuffleButton::Right,
                    MouseButton::Middle => RuffleButton::Middle,
                    _ => RuffleButton::Unknown,
                };
                let (x, y) = (
                    self.mouse_pos.x * render_scale(),
                    self.mouse_pos.y * render_scale(),
                );
                #[cfg(not(target_os = "ios"))]
                if state == ElementState::Pressed {
                    self.pending_input = Some(Instant::now());
                }
                let ev = match state {
                    ElementState::Pressed => PlayerEvent::MouseDown {
                        x,
                        y,
                        button: btn,
                        index: None,
                    },
                    ElementState::Released => PlayerEvent::MouseUp { x, y, button: btn },
                };
                self.with_player(|p| {
                    // 触屏设备切回鼠标时，同一位置按下前可能没有移动事件。
                    if state == ElementState::Pressed {
                        p.set_mouse_in_stage(true);
                    }
                    p.handle_event(ev)
                });
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64,
                    MouseScrollDelta::PixelDelta(p) => p.y / 100.0,
                };
                self.with_player(|p| {
                    p.handle_event(PlayerEvent::MouseWheel {
                        delta: MouseWheelDelta::Lines(lines),
                    })
                });
            }
            WindowEvent::ModifiersChanged(new) => {
                self.modifiers = new;
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let key = keymap::winit_input_to_ruffle_key_descriptor(&event);
                let modifiers = self.modifiers;
                #[cfg(not(target_os = "ios"))]
                if event.state == ElementState::Pressed {
                    self.pending_input = Some(Instant::now());
                }
                match event.state {
                    ElementState::Pressed => {
                        self.keys_held.insert(key);
                    }
                    ElementState::Released => {
                        self.keys_held.remove(&key);
                    }
                }
                self.with_player(|p| match event.state {
                    ElementState::Pressed => {
                        p.handle_event(PlayerEvent::KeyDown { key });
                        if let Some(code) = keymap::winit_to_ruffle_text_control(&event, modifiers)
                        {
                            // 复制/粘贴/剪切/全选/回车/光标移动等
                            p.handle_event(PlayerEvent::TextControl { code });
                        } else if let Some(text) = &event.text {
                            // 普通字符输入(英文/数字/符号)
                            for codepoint in text.chars() {
                                p.handle_event(PlayerEvent::TextInput { codepoint });
                            }
                        }
                    }
                    ElementState::Released => {
                        p.handle_event(PlayerEvent::KeyUp { key });
                    }
                });
            }
            // 失焦(Alt+Tab / Cmd+Tab 切走):抬键事件会被别的窗口收走,这里统一补发抬起,
            // 否则切回来人物一直走(卡键)。
            WindowEvent::Focused(false) => {
                self.release_all_inputs("失焦");
            }
            WindowEvent::Ime(ime) => {
                // 输入法(中文等):预编辑 + 提交
                self.with_player(|p| match ime {
                    Ime::Preedit(text, cursor) => {
                        p.handle_event(PlayerEvent::Ime(ImeEvent::Preedit(text, cursor)));
                    }
                    Ime::Commit(text) => {
                        p.handle_event(PlayerEvent::Ime(ImeEvent::Commit(text)));
                    }
                    Ime::Enabled | Ime::Disabled => {}
                });
            }
            _ => {}
        }

        // 输入即请求重绘(桌面):上面任一窗口事件(移动/点击/滚轮/键盘/缩放)处理后,
        // 若引擎变脏,立即请求一次重绘,而不是等下一次 about_to_wait 的 tick(最坏 ~33ms@30fps 后)。
        // 让 hover 高亮/点击反馈在下一个 vblank 就上屏、更跟手。零额外 GPU:仅 needs_render 为真才请求;
        // RedrawRequested 渲染后 needs_render 已清零,不会自触发。iOS 走帧率锁 tick 兜底,无需此路径。
        #[cfg(not(target_os = "ios"))]
        if self.with_player(|p| p.needs_render()).unwrap_or(false) {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
    }

    // 锁帧驱动:推进 tokio 异步 + 按 SWF 帧率 tick + 仅脏时请求重绘 + 睡到下一帧(渲染在 RedrawRequested 做)
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        #[cfg(all(target_os = "ios", target_abi = "sim"))]
        let host_start = self.frame_gap.as_ref().map(|_| Instant::now());
        #[cfg(target_os = "ios")]
        if !ios_scene::active() {
            el.set_control_flow(ControlFlow::Wait);
            return;
        }
        enter_runtime!(self);
        #[cfg(target_os = "ios")]
        if self.gamepad.as_ref().is_some_and(|gp| gp.take_layout_change()) {
            self.relayout_overlays();
            self.settings_ui_dirty = true;
        }
        #[cfg(target_os = "ios")]
        if let Some(action) = self.gamepad.as_ref().and_then(|gp| gp.take_menu()) {
            let before = self.held_gamepad_keys();
            self.gamepad_touches.values_mut().for_each(|t| *t = GamepadTouch::Swallow);
            self.emit_gamepad_changes(&before);
            match action {
                ios_gamepad::GamepadHit::Settings => {
                    self.cancel_game_touch();
                    if let Some(ui) = &mut self.settings_ui {
                        ui.set_open(true);
                        self.settings_ui_dirty = true;
                    }
                }
                ios_gamepad::GamepadHit::Toggle => {
                    if let Some(gp) = self.gamepad.as_mut() {
                        gp.toggle();
                        self.relayout_overlays();
                    }
                }
                _ => {}
            }
        }
        #[cfg(target_os = "ios")]
        if let Some(overlap) = self.gamepad.as_mut().and_then(|gp| gp.keyboard_change()) {
            self.with_player(|p| p.set_mole_keyboard(overlap));
        }
        #[cfg(target_os = "ios")]
        if !self.native_login
            && let (Some(window), Some(player)) = (&self.window, &self.player)
            && self.disconnect.requested(window, player)
        {
            self.return_to_login();
        }
        if self.last_mem_breakdown.elapsed() >= Duration::from_secs(10) {
            self.last_mem_breakdown = Instant::now();
            self.log_mem_breakdown();
        }
        // 主 SWF 加载失败 → 退避后重新发起(2、4、8 秒,之后每 10 秒),直到成功。
        // 没有它,启动时网络抖一下就永久黑屏;有了它,断网启动后连上网会自己恢复。
        let failed = mole::ROOT_LOAD_FAILED.swap(false, Ordering::Relaxed);
        if self.root_retry.poll(Instant::now(), failed) {
            self.with_player(|p| {
                p.fetch_root_movie(
                    mole::server::selected().swf_url.to_string(),
                    vec![],
                    Box::new(|_| {}),
                );
            });
        }
        #[cfg(target_os = "ios")]
        if let (Some(window), Some(kbd)) = (&self.window, &self.kbd) {
            if self.native_login {
                self.native_login = ios_login::poll(window, kbd, |input| {
                    self.with_player(|p| p.mole_login_finish(input)).unwrap_or(false)
                });
            } else if kbd.load(Ordering::Relaxed) && !self.kbd_on
                && mole::server::selected().id == "official"
                && std::env::var("MOLE_IOS_AUTOFILL").as_deref() != Ok("0")
                && let Some((user, pass)) = self.with_player(|p| p.mole_login_focus()).flatten()
            {
                self.native_login = ios_login::open(window, user, pass);
                tracing::info!("官服原生登录表单显示 {}", self.native_login);
            }
        }
        // 软键盘 + iOS 文本工具条按需开关:Flash 文本框聚焦→标志 true→弹软键盘+显示工具条;失焦→收起。
        if let Some(kbd) = &self.kbd {
            let want = kbd.load(Ordering::Relaxed);
            #[cfg(target_os = "ios")]
            let want = want && !self.native_login;
            if want != self.kbd_on {
                self.kbd_on = want;
                if let Some(w) = &self.window {
                    w.set_ime_allowed(want);
                }
                tracing::info!("软键盘 {}", if want { "开" } else { "关" });
                // iOS:同步显示/隐藏纯触摸复制粘贴工具条(显示前按当前屏宽居中布局)
                #[cfg(target_os = "ios")]
                {
                    if let (Some(tb), Some(w)) = (self.textbar.as_mut(), self.window.as_ref()) {
                        if want {
                            let scale = w.scale_factor();
                            let (w_px, _) = surface_dims(w);
                            tb.layout(w_px as f64 / scale, scale);
                        }
                        tb.set_visible(want);
                    }
                    if let Some(gp) = &self.gamepad {
                        gp.set_covered(want || self.settings_ui.as_ref().is_some_and(|ui| ui.open));
                    }
                    // 文本框失焦时清掉粘贴桥缓冲,避免下次拿到陈旧内容
                    if !want {
                        mole::paste_bridge::clear();
                    }
                }
            }
        }
        // iOS:UIPasteControl 授权投递后,这里发一次 TextControl::Paste 让 Ruffle 取 clipboard_content
        #[cfg(target_os = "ios")]
        mole::paste_bridge::dispatch(self.kbd_on && !self.native_login, || {
            self.with_player(|p| {
                p.handle_event(PlayerEvent::TextControl {
                    code: ruffle_core::events::TextControlCode::Paste,
                })
            });
            tracing::info!("UIPasteControl→粘贴已注入");
        });
        // 帧率锁定 + 脏标记:按 SWF 帧率 tick,只在内容真变化(needs_render)时请求重绘,然后睡到下一帧。
        // 摩尔庄园 ~24-30fps,屏幕 60Hz 时这砍掉约一半 GPU/发热;挂机/对话框近乎 0 重绘。
        let now = Instant::now();
        let raw_dt_ms = now.duration_since(self.last_tick).as_secs_f64() * 1000.0;
        self.last_tick = now;
        let dt_ms = self.clamp_tick_dt(raw_dt_ms);
        let tick_start = Instant::now();
        let (needs_render, til) = self
            .with_player(|p| {
                p.tick(FloatDuration::from_millis(dt_ms));
                (p.needs_render(), p.time_til_next_frame())
            })
            .unwrap_or((false, Duration::from_millis(16)));
        let tick_us = tick_start.elapsed().as_micros();
        self.perf_tick_sum_us += tick_us;
        self.perf_tick_max_us = self.perf_tick_max_us.max(tick_us);
        // 设置浮层:打开时每轮运行界面并强制出帧;关闭后再画一帧把它擦掉。
        #[cfg(not(target_os = "android"))]
        let needs_render = overlay_input::update_frame(needs_render, || self.settings_ui_frame());
        // 变换插值模式:逻辑仍锁 24fps(tick 内部累加器决定),但每轮都出帧(~60fps),
        // 靠插值 alpha 让显示平滑。非插值模式保持原"仅脏渲染"逻辑。
        #[cfg(not(target_os = "ios"))]
        let interp = interp_enabled();

        // 延迟线 #1:桌面在 tick 后【同轮直渲】,不再 request_redraw 等下一次事件循环——
        //   省掉一次 run-loop 往返(输入→上屏更跟手)。iOS 保留 request_redraw→RedrawRequested(平台约束)。
        #[cfg(not(target_os = "ios"))]
        {
            if interp {
                self.redraw_now(); // 每轮 60fps 出帧
            } else if needs_render {
                self.redraw_now();
            }
        }
        #[cfg(target_os = "ios")]
        let sleep = {
            let active = interp_enabled() && self.with_player(|p| p.is_playing()).unwrap_or(false);
            let (draw, wait) = self.display_clock.schedule(now, active, needs_render, til);
            if draw && let Some(w) = &self.window {
                w.request_redraw();
            }
            wait
        };

        // 内存观测 + 自适应守卫 + 刷新调试 HUD:时间驱动(锁帧后空闲帧计数会停,故按 ~0.5s 间隔评估)。
        #[cfg(target_os = "ios")]
        {
            let since = self.last_mem_check.elapsed();
            if since.as_millis() >= 500 {
                self.last_mem_check = now;
                self.mem_hud_tick(since);
            }
        }

        // 桌面 / 安卓的回收路径:iOS 靠 `os_proc_available_memory` 的余量驱动守卫,但那套是
        // `#[cfg(target_os = "ios")]` 圈死的 —— 桌面与安卓于是**一条回收路径都没有**,而纹理池
        // 同样只进不出(fork 默认跨帧复用 + 池无淘汰),长期玩必然持续上涨。
        // 这里用保守触发:只在【切场景】(navigator 报告有 .swf 请求)且距上次回收 ≥60s 时做一次。
        // 切场景本就有加载停顿,此刻 GC+清池无感;稳态游戏中绝不打扰,不会引入卡顿。
        #[cfg(not(target_os = "ios"))]
        {
            if mole::PENDING_BIG_LOAD_TRIM.load(Ordering::Relaxed)
                && self.last_pool_trim.elapsed().as_secs() >= 60
            {
                mole::PENDING_BIG_LOAD_TRIM.store(false, Ordering::Relaxed);
                self.reclaim_memory("切场景");
            }
        }

        // 桌面性能基线打点(Phase 3):每 ~2s 打印一次
        //   FPS(实渲染帧/秒,锁帧下反映游戏活跃度)| render() CPU 耗时(构建+提交命令,不含 GPU 异步)
        //   | 离屏 churn(池复用后应≈0,create_empty 速率)| 常驻库位图。
        // 设 MOLE_PERF=0 可静音。用外部 `ps -o rss=,%cpu= -p <pid>` 配合看进程级 CPU/RSS。
        #[cfg(not(target_os = "ios"))]
        {
            use std::sync::atomic::Ordering::Relaxed;
            let since = self.last_mem_check.elapsed();
            if since.as_millis() >= 2000 && std::env::var("MOLE_PERF").as_deref() != Ok("0") {
                self.last_mem_check = now;
                let dt = since.as_secs_f64();
                let dframes = self.frames.saturating_sub(self.last_hud_frames);
                self.last_hud_frames = self.frames;
                let fps = dframes as f64 / dt;

                let off_now = ruffle_render::evict::OFFSCREEN_BYTES.load(Relaxed);
                let pool_mb_s =
                    off_now.saturating_sub(self.last_offscreen) as f64 / dt / (1024.0 * 1024.0);
                self.last_offscreen = off_now;
                let empty_now = ruffle_render::evict::EMPTY_BYTES.load(Relaxed);
                let empty_mb_s =
                    empty_now.saturating_sub(self.last_empty) as f64 / dt / (1024.0 * 1024.0);
                self.last_empty = empty_now;

                let res_mb = ruffle_render::evict::RESIDENT_BYTES.load(Relaxed) / (1024 * 1024);
                let render = self.perf_render_stats();
                let (ch, cm, chb, _) = mole::cache::cache_summary();
                let hit_pct = if ch + cm > 0 { ch * 100 / (ch + cm) } else { 0 };
                let cache_mb = chb / (1024 * 1024);
                tracing::info!(
                    "[perf] FPS {fps:>4.0} | {render} | 对冲 {} | 离屏churn 池{pool_mb_s:>4.0}/empty{empty_mb_s:>4.0} MB/s | 常驻 {res_mb}MB | 缓存命中 {ch}/{}({hit_pct}%) 省下载 {cache_mb}MB",
                    mole::cache::hedge_summary(),
                    ch + cm
                );
            }
        }

        // 睡到下一 SWF 帧(或被输入/异步事件提前唤醒),替代原来的 Poll 满速空转。
        // 插值模式改睡 ~16.67ms(60fps 出帧节奏);tick 内部累加器保证逻辑仍只 24fps 推进。
        #[cfg(not(target_os = "ios"))]
        let sleep = if interp {
            Duration::from_micros(16_667)
        } else {
            til
        };

        el.set_control_flow(ControlFlow::WaitUntil(now + sleep));
        #[cfg(all(target_os = "ios", target_abi = "sim"))]
        if let (Some(gap), Some(start)) = (&mut self.frame_gap, host_start) {
            gap.update(start.elapsed(), Duration::from_micros(tick_us as u64));
        }
    }
}

/// 显式给离屏纹理池设容量预算(MoleRuffle 侧的选择,不改 ruffle-fork 默认值)。
///
/// fork 里预算默认 0 = 不修剪(与上游字节级一致,共用本 fork 的其它项目不受影响);
/// MoleRuffle 这里显式开启,让跨帧复用的池不再无界累积:
/// 池按 (尺寸,usage,format,采样数) 精确建 key 且永不淘汰,滤镜/cacheAsBitmap 按对象包围盒开尺寸
/// → 玩久了尺寸组合无界增长,实测可累积 ~1GB,而唯一回收点只有 set_viewport_dimensions。
///
/// 移动端按设备内存分档，桌面默认 512 MiB。显式预算为 0 时不修剪。
fn apply_pool_budget() {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    mole::mem::apply_mobile_pool_budget();
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    if std::env::var("MOLE_POOL_BUDGET_MB").is_err() {
        ruffle_render::evict::set_offscreen_pool_budget_mb(512);
        tracing::info!("离屏纹理池预算 512 MiB");
    }
}

/// 事件循环装配 + 运行主体(桌面 / iOS / 安卓三端共用)。
/// event_loop 由各平台入口按平台方式构造后传入(安卓要 with_android_app)。
pub fn run(event_loop: EventLoop<UserEvent>) -> anyhow::Result<()> {
    let proxy = event_loop.create_proxy();
    #[cfg(target_os = "ios")]
    ios_scene::register(proxy.clone());
    let mut app = App::new(proxy)?;
    event_loop.run_app(&mut app)?;
    Ok(())
}

/// 渲染用的 wgpu 设备(内存分类日志查 GPU 总分配量用)。
static GPU_DEVICE: std::sync::OnceLock<wgpu::Device> = std::sync::OnceLock::new();

/// Metal 设备当前分配的 GPU 资源总量(MB):纹理、缓冲、驱动内部池,全部算上。
#[cfg(any(target_os = "ios", target_os = "macos"))]
fn gpu_allocated_mb() -> Option<u64> {
    let device = GPU_DEVICE.get()?;
    // SAFETY: 只读查询设备属性,不创建 / 销毁任何资源。
    let hal = unsafe { device.as_hal::<wgpu::hal::api::Metal>() }?;
    let bytes = hal.raw_device().lock().current_allocated_size();
    Some(bytes / (1024 * 1024))
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
fn gpu_allocated_mb() -> Option<u64> {
    None
}

/// iOS:在"文稿/logs"下新建本次运行的日志文件(`moleruffle-<启动时刻秒>.log`),只留最近 5 个。
/// 文稿目录开了文件共享,用户也能在"文件"App 里看到。失败就不写文件。
#[cfg(target_os = "ios")]
fn ios_log_file() -> Option<std::fs::File> {
    let dir = dirs::document_dir()?.join("logs");
    std::fs::create_dir_all(&dir).ok()?;
    let mut old: Vec<_> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "log"))
        .collect();
    old.sort();
    let keep = 4; // 加上这次新建的共 5 个
    for path in old.iter().take(old.len().saturating_sub(keep)) {
        let _ = std::fs::remove_file(path);
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    std::fs::File::create(dir.join(format!("moleruffle-{secs}.log"))).ok()
}

/// 桌面 / iOS 入口(bin 的 `fn main()` 调它)。安卓不走这里(见 `android_main`)。
pub fn desktop_main() -> anyhow::Result<()> {
    // ★第一件事★:读开关文件、设各项默认环境变量。必须在任何线程创建之前(见 init_process_env)。
    mole::init_process_env();
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        // winit=error:iOS 上用 Poll 驱动重绘时,winit 会在 ProcessingRedraws 阶段收到 AboutToWait,
        // 每帧刷屏式 warn("processing non RedrawRequested event ...")。这是该 winit 版本 iOS
        // 重绘模型的固有副产物(request_redraw 只能在事件阶段调,不能在 RedrawRequested 里调),
        // 无害但拖累帧率,这里压到 error 消除其每帧 {:#?} 格式化开销。
        tracing_subscriber::EnvFilter::new(
            "warn,winit=error,ruffle=info,avm_trace=info,moleruffle=info",
        )
    });
    // iOS:日志同时写进 App"文稿/logs"(不插线也能录;玩完插线用 ios/pull-logs.sh 拷回)。
    #[cfg(target_os = "ios")]
    {
        use tracing_subscriber::layer::SubscriberExt;
        use tracing_subscriber::util::SubscriberInitExt;
        let file_layer = ios_log_file().map(|file| {
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(std::sync::Mutex::new(file))
        });
        tracing_subscriber::registry()
            .with(filter)
            .with(tracing_subscriber::fmt::layer())
            .with(file_layer)
            .init();
    }
    #[cfg(not(target_os = "ios"))]
    tracing_subscriber::fmt().with_env_filter(filter).init();

    // 渲染快路径(ruffle-fork 里全部默认关、与上游一致;这里一次性全开),随后 init_from_env
    // 读环境变量做单项覆盖(MOLE_XFORM_64K / MOLE_CAB_BLIT / ... =0 关),用于对照和紧急回退。
    // 必须早于创建渲染后端(变换缓冲的容量在那时定下)。
    for applied in mole::FLAGS_APPLIED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
    {
        tracing::info!("开关文件 {applied}");
    }
    ruffle_render::evict::set_fast_paths(true);
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        ruffle_render::evict::set_blend_tiles(true);
        ruffle_render::evict::set_blend_tile_memo(true);
    }
    // 纹理逐出开关:读 MOLE_TEXTURE_EVICT(Phase 1 不设=保持关=行为同现状)。
    ruffle_render::evict::init_from_env();
    apply_pool_budget();

    let srv = mole::server::selected();
    tracing::info!(
        "MoleRuffle 启动 | 服务器 {} | 加载 {}",
        srv.name,
        srv.swf_url
    );
    // 缓存维护(独立线程,不卡事件循环):清 .tmp 孤儿 + 超预算时按最旧删。
    mole::cache::trim_cache_in_background();

    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    run(event_loop)
}

/// 安卓入口:JVM/GameActivity 无原生 main(),android-activity 的 glue 从这里进。
/// winit 开 `android-game-activity` feature 后,GameActivity 的 C 入口会调用本 `android_main`。
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    // ★第一件事★:同 desktop_main。
    mole::init_process_env();
    use winit::platform::android::EventLoopBuilderExtAndroid;

    // tracing → logcat(paranoid-android 的 AndroidLog 写入器)。
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let _ = tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new(
            "warn,ruffle=info,moleruffle=info,moleruffle_desktop=info",
        ))
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(paranoid_android::AndroidLogMakeWriter::new(
                    "moleruffle".to_owned(),
                )),
        )
        .try_init();

    for applied in mole::FLAGS_APPLIED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
    {
        tracing::info!("开关文件 {applied}");
    }
    ruffle_render::evict::set_fast_paths(true);
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        ruffle_render::evict::set_blend_tiles(true);
        ruffle_render::evict::set_blend_tile_memo(true);
    }
    ruffle_render::evict::init_from_env();
    apply_pool_budget();
    let srv = mole::server::selected();
    tracing::info!(
        "MoleRuffle 安卓启动 | 服务器 {} | 加载 {}",
        srv.name,
        srv.swf_url
    );
    mole::cache::trim_cache_in_background();

    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .with_android_app(app)
        .build()
        .expect("android EventLoop build 失败");
    if let Err(e) = run(event_loop) {
        tracing::error!("安卓 run 退出: {e}");
    }
}
