//! 虚拟手柄自适应布局(纯函数,不依赖 UIKit,可在桌面跑单测)。
//!
//! 旧布局把方向键死贴屏幕左下、空格贴右下,不管游戏画面落在哪。问题:
//! - 普通手机横屏(比舞台 960:560 更宽):游戏左右各有黑边,但方向键 192pt 宽,
//!   在 17 Pro Max 上仍压住游戏左下角约 90pt,正好挡住摩尔庄园底部工具栏;
//! - 折叠屏展开 / iPad(比舞台更"方"):左右没有黑边了,手柄整个压在游戏上。
//!
//! Duo 横屏官服优先让原舞台按全宽等比显示，顶部放设置与手柄入口。下面是回退布局。
//! 规则(配合 core 在移动端把舞台对齐设为贴顶,见 `apply_mole_settings`):
//! - **底栏模式**:屏幕比舞台更方时,游戏贴顶,上下余量合成底部一整条。底栏够高放两行
//!   就用键盘式倒 T(↑ 在上,← ↓ → 在下);只够一行就排成一行 ← ↑ ↓ →。空格和切换钮在右侧。
//!   代表设备:iPhone Duo 内屏(1.42)/外屏(1.46)、小米 18 Fold 内屏(1.41)、iPad。
//! - **侧栏模式**:屏幕更宽且左右黑边宽到放得下方向键十字时,方向键放左黑边、空格放右黑边。
//! - **叠放模式**:黑边太窄(比例接近 12:7,如普通手机)时退回旧的角落半透明叠放。
//!
//! 所有尺寸单位是**逻辑点**(iOS pt / 安卓 dp),与缩放无关。安卓壳的 Kotlin 版照此移植。

/// 舞台宽高比(Client.swf 固定 960×560)。
pub const STAGE_ASPECT: f64 = 960.0 / 560.0;
/// 最小触控尺寸:苹果人机界面指南 44pt,低于此值容易点错。
pub const MIN_BTN: f64 = 44.0;
/// 按钮最大边长(再大就笨重了)。
pub const MAX_BTN: f64 = 64.0;
/// 栏内边距(空间充裕时)。
const MARGIN: f64 = 10.0;
/// 栏内边距下限(空间紧张时)。
const MIN_MARGIN: f64 = 2.0;
/// 键间距(倒 T / 单排时用;十字不留缝,保持旧手感)。
const GAP: f64 = 6.0;
/// 切换钮尺寸。
const TG_W: f64 = 56.0;
const TG_H: f64 = 44.0;
/// 叠放模式沿用旧常量,保证普通手机手感不变。
const LEGACY_BTN: f64 = 64.0;
const LEGACY_EDGE: f64 = 30.0;
const LEGACY_SP_W: f64 = 150.0;
const LEGACY_GAP: f64 = 12.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> f64 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }
    /// 两矩形是否有面积重叠(贴边不算)。
    pub fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
}

/// 安全区留白(刘海/灵动岛/底部横条/圆角)。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    RightRail,
    /// 底部一条,方向键为倒 T(两行)。
    BottomBarT,
    /// 底部一条,方向键单排(一行)。
    BottomBarRow,
    /// 左右黑边。
    SideBars,
    /// 叠在游戏角落(旧行为)。
    Overlay,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PadLayout {
    pub mode: Mode,
    /// 游戏画面在屏幕上的位置。
    pub game: Rect,
    pub up: Rect,
    pub down: Rect,
    pub left: Rect,
    pub right: Rect,
    pub space: Rect,
    pub toggle: Rect,
}

impl PadLayout {
    /// 全部按钮(含切换钮)。
    pub fn buttons(&self) -> [Rect; 6] {
        [self.up, self.down, self.left, self.right, self.space, self.toggle]
    }
}

/// 游戏画面在屏幕上的位置。与引擎 ShowAll + 贴顶对齐的计算一致:
/// 宽屏时高度撑满、水平居中;方屏时宽度撑满、贴顶。
pub fn game_rect(w: f64, h: f64) -> Rect {
    if w / h >= STAGE_ASPECT {
        let gw = h * STAGE_ASPECT;
        Rect::new((w - gw) / 2.0, 0.0, gw, h)
    } else {
        Rect::new(0.0, 0.0, w, w / STAGE_ASPECT)
    }
}

/// 计算手柄布局。`w`/`h` 为全屏逻辑尺寸,`safe` 为安全区留白。
pub fn compute(w: f64, h: f64, safe: Insets) -> PadLayout {
    compute_with(w, h, safe, false)
}

/// 同 [`compute`];`force_overlay` = 玩家在设置里选了"总是叠在游戏角落"(老布局)。
pub fn compute_with(w: f64, h: f64, safe: Insets, force_overlay: bool) -> PadLayout {
    let game = game_rect(w, h);

    if force_overlay {
        // 直接落到下面的叠放布局。
    } else if w / h < STAGE_ASPECT {
        // 方屏:底部余量 = 屏幕高 - 游戏高(贴顶后全部在下方),再扣掉底部安全区(横条手势区)。
        let avail = h - game.bottom() - safe.bottom;
        let left0 = safe.left + MARGIN;
        let right_edge = w - safe.right - MARGIN;

        // 按 rows 行排布时的(按钮边长, 上下边距)。边距随空间自适应(2~10pt),
        // 优先保证按钮不小于最小触控尺寸 —— iPhone Duo 外屏底栏扣掉横条只剩 ~50pt,
        // 固定留 10pt 边距就连一排都放不下了。
        let fit = |rows: f64| -> Option<(f64, f64)> {
            let need = rows * MIN_BTN + (rows - 1.0) * GAP;
            if avail < need + 2.0 * MIN_MARGIN {
                return None;
            }
            let m = ((avail - need) / 2.0).min(MARGIN);
            let btn = ((avail - 2.0 * m - (rows - 1.0) * GAP) / rows).min(MAX_BTN);
            Some((btn, m))
        };

        // 优先倒 T(两行,手感最接近键盘方向键)。
        if let Some((btn_t, m)) = fit(2.0) {
            let y1 = h - safe.bottom - m - btn_t; // 下排
            let y0 = y1 - GAP - btn_t; // 上排
            let step = btn_t + GAP;
            return bottom_bar(
                Mode::BottomBarT,
                game,
                Rect::new(left0 + step, y0, btn_t, btn_t),
                Rect::new(left0 + step, y1, btn_t, btn_t),
                Rect::new(left0, y1, btn_t, btn_t),
                Rect::new(left0 + 2.0 * step, y1, btn_t, btn_t),
                btn_t,
                y1,
                right_edge,
            );
        }
        // 只够一行:← ↑ ↓ →。
        if let Some((btn_r, m)) = fit(1.0) {
            let y = h - safe.bottom - m - btn_r;
            let step = btn_r + GAP;
            return bottom_bar(
                Mode::BottomBarRow,
                game,
                Rect::new(left0 + step, y, btn_r, btn_r),
                Rect::new(left0 + 2.0 * step, y, btn_r, btn_r),
                Rect::new(left0, y, btn_r, btn_r),
                Rect::new(left0 + 3.0 * step, y, btn_r, btn_r),
                btn_r,
                y,
                right_edge,
            );
        }
    } else {
        // 宽屏:两侧黑边宽度(左右对称;安全区取较大一侧,保证两边都放得下)。
        let bar_w = game.x - safe.left.max(safe.right) - 2.0 * MARGIN;
        let btn = (bar_w / 3.0).min(MAX_BTN);
        if btn >= MIN_BTN {
            // 方向键十字:左黑边内水平居中,贴底。
            let cx = safe.left + MARGIN + (bar_w - 3.0 * btn) / 2.0;
            let cy = h - safe.bottom - MARGIN - 3.0 * btn;
            // 右黑边:切换钮贴底,空格在它上方,宽度占满可用栏宽。
            let rx = game.right() + MARGIN;
            let toggle = Rect::new(rx + (bar_w - TG_W).max(0.0) / 2.0, h - safe.bottom - MARGIN - TG_H, TG_W.min(bar_w), TG_H);
            let space = Rect::new(rx, toggle.y - GAP - btn, bar_w, btn);
            return PadLayout {
                mode: Mode::SideBars,
                game,
                up: Rect::new(cx + btn, cy, btn, btn),
                left: Rect::new(cx, cy + btn, btn, btn),
                right: Rect::new(cx + 2.0 * btn, cy + btn, btn, btn),
                down: Rect::new(cx + btn, cy + 2.0 * btn, btn, btn),
                space,
                toggle,
            };
        }
    }

    // 叠放:沿用旧布局(方向键十字左下、空格与切换钮右下),普通手机手感不变。
    let gx = LEGACY_EDGE;
    let gy = h - LEGACY_EDGE - 3.0 * LEGACY_BTN;
    let tg_x = w - LEGACY_EDGE - TG_W;
    let tg_y = h - LEGACY_EDGE - TG_H;
    PadLayout {
        mode: Mode::Overlay,
        game,
        up: Rect::new(gx + LEGACY_BTN, gy, LEGACY_BTN, LEGACY_BTN),
        left: Rect::new(gx, gy + LEGACY_BTN, LEGACY_BTN, LEGACY_BTN),
        right: Rect::new(gx + 2.0 * LEGACY_BTN, gy + LEGACY_BTN, LEGACY_BTN, LEGACY_BTN),
        down: Rect::new(gx + LEGACY_BTN, gy + 2.0 * LEGACY_BTN, LEGACY_BTN, LEGACY_BTN),
        space: Rect::new(tg_x - LEGACY_GAP - LEGACY_SP_W, h - LEGACY_EDGE - LEGACY_BTN, LEGACY_SP_W, LEGACY_BTN),
        toggle: Rect::new(tg_x, tg_y, TG_W, TG_H),
    }
}

/// 底栏右侧:切换钮贴右,空格在它左边,与方向键下排同一基线。
#[allow(clippy::too_many_arguments)]
fn bottom_bar(
    mode: Mode,
    game: Rect,
    up: Rect,
    down: Rect,
    left: Rect,
    right: Rect,
    btn: f64,
    row_y: f64,
    right_edge: f64,
) -> PadLayout {
    let tg_h = TG_H.min(btn);
    let toggle = Rect::new(right_edge - TG_W, row_y + (btn - tg_h) / 2.0, TG_W, tg_h);
    let sp_w = (btn * 2.4).max(120.0);
    let space = Rect::new(toggle.x - GAP * 2.0 - sp_w, row_y, sp_w, btn);
    PadLayout { mode, game, up, down, left, right, space, toggle }
}

/// 十字键四个方向:`[上, 下, 左, 右]`。
pub type Dirs = [bool; 4];

/// 按下阈值与松开阈值(相对十字区半宽/半高的比例)。两者之间是滞回带,防止手指停在
/// 边界附近时方向来回跳。思路参考 OmniPad 的 DPadCore(MIT,按轴独立判定),阈值另加了滞回。
const DPAD_PRESS: f64 = 0.3;
const DPAD_RELEASE: f64 = 0.2;

/// 十字键:手指位置 → 按住的方向。整个十字区(四个箭头的外接矩形 `area`)当成一个控件,
/// 按手指相对中心的位置横竖两轴分别判断,两轴都过阈值即斜走;手指滑出十字区也照常判断
/// (坐标夹到 ±1),直到抬起。`prev` 是这根手指上一次的结果(滞回用)。
pub fn dpad_dirs(x: f64, y: f64, area: Rect, prev: Dirs) -> Dirs {
    let half_w = (area.w / 2.0).max(1.0);
    let half_h = (area.h / 2.0).max(1.0);
    let nx = ((x - (area.x + half_w)) / half_w).clamp(-1.0, 1.0);
    let ny = ((y - (area.y + half_h)) / half_h).clamp(-1.0, 1.0);
    let axis = |v: f64, neg_was: bool, pos_was: bool| -> (bool, bool) {
        let neg = if neg_was { v < -DPAD_RELEASE } else { v < -DPAD_PRESS };
        let pos = if pos_was { v > DPAD_RELEASE } else { v > DPAD_PRESS };
        (neg, pos)
    };
    let (up, down) = axis(ny, prev[0], prev[1]);
    let (left, right) = axis(nx, prev[2], prev[3]);
    [up, down, left, right]
}

#[cfg(test)]
mod tests {

    #[test]
    fn dpad_axis_split_diagonal_and_hysteresis() {
        let area = Rect::new(0.0, 0.0, 200.0, 200.0);
        let none = [false; 4];
        // 中心附近:不按任何方向
        assert_eq!(dpad_dirs(100.0, 100.0, area, none), none);
        // 正上方
        assert_eq!(dpad_dirs(100.0, 20.0, area, none), [true, false, false, false]);
        // 右下斜角
        assert_eq!(dpad_dirs(190.0, 190.0, area, none), [false, true, false, true]);
        // 滑到左边:上松开、左按下(单指换向)
        let up = [true, false, false, false];
        assert_eq!(dpad_dirs(10.0, 100.0, area, up), [false, false, true, false]);
        // 滞回:比例 0.25(介于 0.2 与 0.3)时保持原状态
        let y = 100.0 - 0.25 * 100.0;
        assert_eq!(dpad_dirs(100.0, y, area, none), none);
        assert_eq!(dpad_dirs(100.0, y, area, up), up);
        // 滑出十字区仍按方向判断
        assert_eq!(dpad_dirs(-500.0, 100.0, area, none), [false, false, true, false]);
    }
    use super::*;

    /// 各机型横屏逻辑尺寸 + 大致安全区。
    const IPHONE_17PM: (f64, f64, Insets) =
        (956.0, 440.0, Insets { left: 62.0, right: 62.0, top: 0.0, bottom: 21.0 });
    /// iPhone Duo 内屏 1878×2670 px @3x,横屏 890×626pt(官方规格,2026-09)。
    const DUO_INNER: (f64, f64, Insets) =
        (890.0, 626.0, Insets { left: 0.0, right: 0.0, top: 0.0, bottom: 20.0 });
    /// iPhone Duo 外屏 1398×2034 px @3x,横屏 678×466pt。
    const DUO_OUTER: (f64, f64, Insets) =
        (678.0, 466.0, Insets { left: 44.0, right: 44.0, top: 0.0, bottom: 20.0 });
    /// 小米 18 Fold 内屏 2364×1672 px,约 2.625 倍 → 900×637dp。
    const XIAOMI_FOLD_INNER: (f64, f64, Insets) =
        (900.0, 637.0, Insets { left: 0.0, right: 0.0, top: 0.0, bottom: 16.0 });
    /// iPad Pro 11" 横屏 1194×834pt(比例 1.43,是折叠屏内屏的现成替身)。
    const IPAD_11: (f64, f64, Insets) =
        (1194.0, 834.0, Insets { left: 0.0, right: 0.0, top: 24.0, bottom: 20.0 });
    /// 超宽屏(21:9 安卓机横屏约 960×411dp;以及更宽的桌面比例)。
    const ULTRAWIDE: (f64, f64, Insets) =
        (1400.0, 500.0, Insets { left: 0.0, right: 0.0, top: 0.0, bottom: 0.0 });

    fn check_invariants(name: &str, (w, h, safe): (f64, f64, Insets)) -> PadLayout {
        let l = compute(w, h, safe);
        for b in l.buttons() {
            // 不出屏幕
            assert!(b.x >= 0.0 && b.y >= 0.0 && b.right() <= w + 0.01 && b.bottom() <= h + 0.01,
                "{name}: 按钮出界 {b:?}");
        }
        if l.mode != Mode::Overlay {
            for b in l.buttons() {
                // 非叠放模式:任何按钮都不压游戏画面
                assert!(!b.overlaps(&l.game), "{name} {:?}: 按钮 {b:?} 压住了游戏 {:?}", l.mode, l.game);
                // 不进底部安全区(横条手势区)
                assert!(b.bottom() <= h - safe.bottom + 0.01, "{name}: 按钮进了底部安全区 {b:?}");
            }
            for b in [l.up, l.down, l.left, l.right] {
                assert!(b.w >= MIN_BTN && b.h >= MIN_BTN, "{name}: 方向键小于最小触控尺寸 {b:?}");
            }
        }
        // 按钮之间互不重叠
        let bs = l.buttons();
        for i in 0..bs.len() {
            for j in (i + 1)..bs.len() {
                assert!(!bs[i].overlaps(&bs[j]), "{name}: 按钮 {i} 与 {j} 重叠 {:?} {:?}", bs[i], bs[j]);
            }
        }
        l
    }

    #[test]
    fn 普通手机_黑边太窄_退回旧叠放布局_手感不变() {
        let l = check_invariants("17PM", IPHONE_17PM);
        assert_eq!(l.mode, Mode::Overlay);
        assert_eq!(l.left, Rect::new(30.0, 440.0 - 30.0 - 128.0, 64.0, 64.0));
    }

    #[test]
    fn iphone_duo_内屏_游戏贴顶_手柄进底栏_不压画面() {
        let l = check_invariants("Duo 内屏", DUO_INNER);
        assert!(matches!(l.mode, Mode::BottomBarRow | Mode::BottomBarT), "{:?}", l.mode);
        assert_eq!(l.game.y, 0.0, "游戏应贴顶");
    }

    #[test]
    fn iphone_duo_外屏_同样进底栏() {
        let l = check_invariants("Duo 外屏", DUO_OUTER);
        assert!(matches!(l.mode, Mode::BottomBarRow | Mode::BottomBarT), "{:?}", l.mode);
    }

    #[test]
    fn 小米18fold_内屏_进底栏() {
        let l = check_invariants("小米 Fold 内屏", XIAOMI_FOLD_INNER);
        assert!(matches!(l.mode, Mode::BottomBarRow | Mode::BottomBarT), "{:?}", l.mode);
    }

    #[test]
    fn ipad_底栏够高_用倒t() {
        let l = check_invariants("iPad 11", IPAD_11);
        assert_eq!(l.mode, Mode::BottomBarT);
        // 倒 T:↑ 在 ↓ 正上方
        assert_eq!(l.up.x, l.down.x);
        assert!(l.up.bottom() <= l.down.y);
    }

    #[test]
    fn 设置为总是叠放时_任何屏幕都用旧布局() {
        for (w, h, safe) in [ULTRAWIDE, DUO_INNER, IPAD_11] {
            assert_eq!(compute_with(w, h, safe, true).mode, Mode::Overlay);
        }
    }

    #[test]
    fn 超宽屏_手柄进左右黑边() {
        let l = check_invariants("超宽", ULTRAWIDE);
        assert_eq!(l.mode, Mode::SideBars);
        assert!(l.left.right() <= l.game.x && l.space.x >= l.game.right());
    }

    #[test]
    fn 折叠与展开来回切换_布局都成立() {
        // 模拟 iPhone Duo 合上(外屏)→ 展开(内屏)→ 再合上
        for dims in [DUO_OUTER, DUO_INNER, DUO_OUTER, XIAOMI_FOLD_INNER, IPHONE_17PM] {
            check_invariants("切换", dims);
        }
    }

    #[test]
    fn game_rect_与引擎_showall_贴顶一致() {
        // 宽屏:高度撑满,水平居中
        let g = game_rect(1200.0, 560.0);
        assert!((g.h - 560.0).abs() < 1e-9 && (g.x - 120.0).abs() < 1e-9 && g.y == 0.0);
        // 方屏:宽度撑满,贴顶
        let g = game_rect(960.0, 800.0);
        assert!((g.w - 960.0).abs() < 1e-9 && (g.h - 560.0).abs() < 1e-9 && g.y == 0.0);
    }
}

/// 右侧常驻设置与手柄，移动和动作键只在手柄打开时出现。
#[derive(Debug, Clone, Copy)]
pub struct PhoneLayout {
    pub pad: PadLayout,
    pub settings: Rect,
    pub dock: bool,
}

#[cfg(test)]
fn phone(w: f64, h: f64, safe: Insets, visible: bool) -> Option<PhoneLayout> {
    phone_with_status(w, h, safe, visible, None)
}

/// 将系统侧栏与游戏操作栏合并，避免把同一块空间扣两次。
/// 左上角留出屏幕圆角内接矩形的最小边距，保护贴边的 SWF 标志。
pub fn phone_screen(
    w: f64,
    h: f64,
    mut safe: Insets,
    visible: bool,
    mut status: Option<Rect>,
    radius: f64,
) -> Option<PhoneLayout> {
    let compact = w > h && w / h < 1.6;
    let mut inset = 0.0;
    if compact && safe.left < 20.0 {
        // 仅当右侧留白足以容纳整组按钮时才复用，系统项及其交互边距仍需避开。
        if safe.right >= 68.0 && safe.right <= 0.2 * w {
            let edge = w - safe.right;
            let existing = status.unwrap_or(Rect::new(edge, 0.0, safe.right, 162.0));
            if existing.bottom() + 140.0 < h - safe.bottom {
                let x = existing.x.min(edge);
                status = Some(Rect::new(x, 0.0, w - x, existing.bottom()));
                safe.right = 0.0;
            }
        }
        inset = (radius * (1.0 - std::f64::consts::FRAC_1_SQRT_2)).ceil();
        safe.left = safe.left.max(inset);
    }
    phone_layout(w, h, safe, visible, status, inset)
}

#[cfg(test)]
fn phone_with_status(
    w: f64,
    h: f64,
    safe: Insets,
    visible: bool,
    status: Option<Rect>,
) -> Option<PhoneLayout> {
    phone_layout(w, h, safe, visible, status, 0.0)
}

fn phone_layout(
    w: f64,
    h: f64,
    safe: Insets,
    visible: bool,
    status: Option<Rect>,
    inset: f64,
) -> Option<PhoneLayout> {
    let aw = w - safe.left - safe.right;
    let ah = h - safe.top - safe.bottom;
    if w <= h || aw < 328.0 || ah < 224.0 {
        return None;
    }
    let side = (ah * 0.115).clamp(MIN_BTN, 56.0);
    // Duo 展开横屏的系统状态条悬在右上角，UIKit 的右侧安全边距仍可能为零。
    let duo = status.is_some() || (w / h < 1.6 && safe.right < 20.0);
    let reserved = status.map_or(if duo { 78.0 } else { 0.0 }, |r| w - safe.right - r.x);
    let rail_w = (side + 12.0).max(reserved);
    let x = w - safe.right - (rail_w + side) / 2.0;
    let end = h - safe.bottom - 6.0;
    let button = |y| Rect::new(x, y, side, side);
    let content_w = aw - rail_w;
    let top = if duo { inset } else { safe.top.max(inset) };
    // 仅在原画面下方已有足够空间时启用底部操作区。切换手柄不改变舞台坐标。
    let spare = end - top - content_w / STAGE_ASPECT;
    let dock = spare >= MIN_BTN + 6.0 && content_w >= 360.0;
    let two_rows = !dock || spare >= 2.0 * MIN_BTN + GAP + 6.0;
    let group_h = if visible && !dock {
        3.0 * side + 16.0
    } else {
        2.0 * side + 8.0
    };
    let first_y = safe
        .top
        .max(status.map_or(if duo { 168.0 } else { 0.0 }, |r| r.bottom() + 6.0));
    if status.is_some() && first_y + group_h > end {
        // 系统元素占满右侧时将整条操作栏内移。
        return phone_layout(
            w,
            h,
            Insets {
                right: safe.right + reserved,
                ..safe
            },
            visible,
            None,
            inset,
        );
    }
    let start = (safe.top + (ah - group_h) * 0.5)
        .max(first_y)
        .min(end - group_h);
    let settings = button(start);
    let toggle = button(start + side + 8.0);
    let size = if two_rows {
        (spare - GAP - 6.0) / 2.0
    } else {
        spare - 6.0
    }
    .clamp(MIN_BTN, MAX_BTN);
    let rows_h = if two_rows { 2.0 * size + GAP } else { size };
    let y = end
        - rows_h
        - if dock {
            (spare - rows_h - 6.0) * 0.5
        } else {
            0.0
        };
    let first = safe.left
        + if dock {
            (content_w * 0.05).min(40.0)
        } else {
            8.0
        };
    let step = size + GAP;
    let row = |slot: f64| Rect::new(first + step * slot, y + rows_h - size, size, size);
    let space = if dock {
        let width = (content_w * 0.23).clamp(88.0, 180.0);
        Rect::new(
            w - safe.right - (first - safe.left) - width,
            y + (rows_h - size) * 0.5,
            width,
            size,
        )
    } else {
        button(start + 2.0 * (side + 8.0))
    };
    let content_h = if visible && !dock {
        y - top - 6.0
    } else {
        h - top - safe.bottom
    };
    let gw = content_w.min(content_h * STAGE_ASPECT);
    let gh = gw / STAGE_ASPECT;
    let game = Rect::new(
        safe.left + (content_w - gw) / 2.0,
        if dock {
            top
        } else {
            top + ((content_h - gh) * 0.5).max(0.0)
        },
        gw,
        gh,
    );
    Some(PhoneLayout {
        settings,
        dock,
        pad: PadLayout {
            mode: Mode::RightRail,
            game,
            toggle,
            space,
            left: row(0.0),
            down: row(if two_rows { 1.0 } else { 2.0 }),
            right: row(if two_rows { 2.0 } else { 3.0 }),
            up: Rect::new(first + step, y, size, size),
        },
    })
}

#[cfg(test)]
mod rail_tests {
    use super::*;
    #[test]
    fn phone_landscape_keeps_game_and_controls_inside_safe_area() {
        for (w, h, left, right, bottom) in [
            (678., 466., 84., 0., 34.),
            (678., 466., 0., 84., 34.),
            (890., 626., 0., 0., 20.),
            (956., 440., 62., 62., 21.),
            (844., 390., 47., 47., 21.),
            (568., 320., 0., 0., 0.),
        ] {
            let safe = Insets {
                left,
                right,
                bottom,
                top: 0.,
            };
            let l = phone(w, h, safe, true).unwrap();
            let mut all = l.pad.buttons().to_vec();
            all.push(l.settings);

            for (i, k) in all.iter().enumerate() {
                assert!(
                    k.w >= 44.
                        && k.h >= 44.
                        && k.x >= left
                        && k.y >= 0.
                        && k.right() <= w - right + 0.01
                        && k.bottom() <= h - bottom + 0.01,
                    "{w} {k:?}"
                );
                assert!(!k.overlaps(&l.pad.game), "{w} {k:?} {:?}", l.pad.game);
                assert!(!all[..i].iter().any(|m| k.overlaps(m)));
            }
            assert!(
                l.pad.game.x >= left
                    && l.pad.game.right() <= l.settings.x
                    && l.pad.game.bottom() <= h - bottom
            );
            assert!((l.pad.game.w / l.pad.game.h - STAGE_ASPECT).abs() < 1e-8);
            assert_eq!(l.pad.toggle.x, l.settings.x);
        }
    }
}

#[cfg(test)]
#[test]
fn duo_status_and_buttons_do_not_intersect() {
    // 真机 951 × 669 pt：系统侧边状态区约占右上角 76 × 160 pt。
    for visible in [false, true] {
        let r = phone(
            951.,
            669.,
            Insets {
                bottom: 34.,
                ..Default::default()
            },
            visible,
        )
        .unwrap();
        let status = Rect::new(875., 0., 76., 160.);
        for button in [r.settings, r.pad.toggle, r.pad.space] {
            assert!(!button.overlaps(&status), "{button:?}");
            assert!(!button.overlaps(&r.pad.game));
        }
        assert!(!r.pad.game.overlaps(&status));
    }
}

#[cfg(test)]
#[test]
fn duo_keeps_all_four_corners_when_toggling_controls() {
    let r = phone(
        951.,
        669.,
        Insets {
            top: 82.,
            bottom: 34.,
            ..Default::default()
        },
        false,
    )
    .unwrap();
    let g = r.pad.game;
    assert!((g.w / g.h - STAGE_ASPECT).abs() < 1e-9);
    assert_eq!((g.x, g.y), (0., 0.));
    assert_eq!(
        g,
        phone(
            951.,
            669.,
            Insets {
                top: 82.,
                bottom: 34.,
                ..Default::default()
            },
            true
        )
        .unwrap()
        .pad
        .game
    );
    assert_eq!(g.right(), 873.);
    assert!(g.bottom() < 669. - 34.);
}

#[test]
fn status_margin_changes_are_respected() {
    let safe = Insets {
        top: 82.,
        bottom: 34.,
        ..Default::default()
    };
    for rect in [
        Rect::new(840., 0., 111., 289.),
        Rect::new(862., 0., 89., 530.),
    ] {
        let r = phone_with_status(951., 669., safe, true, Some(rect)).unwrap();
        for item in [r.pad.game, r.pad.toggle, r.settings, r.pad.space] {
            assert!(!item.overlaps(&rect));
        }
    }
}

#[test]
fn duo_reuses_rail_and_clears_rounded_corner() {
    for visible in [false, true] {
        let safe = Insets {
            right: 84.,
            bottom: 34.,
            ..Default::default()
        };
        let r = phone_screen(951., 669., safe, visible, None, 60.).unwrap();
        let g = r.pad.game;
        assert_eq!(g.right(), 867.);
        assert!(g.x >= 18. && g.y >= 18.);
        assert!(r.settings.x >= g.right() && r.settings.y >= 168.);
        assert!((g.w / g.h - STAGE_ASPECT).abs() < 1e-8);
        assert!(r.pad.buttons().iter().all(|b| !b.overlaps(&g)));
    }
}

/// 复用布局已扣除右侧系统区域和玻璃按钮的边界，避免二次扣减安全区。
/// 返回完整地图在屏幕中的位置，以及以影片像素为单位的上、下、手势、左侧边距。
pub fn expanded_view(layout: PhoneLayout, h: f64, safe: Insets) -> Option<(Rect, [f64; 4])> {
    let width = layout.pad.game.right();
    let scale = width / 960.;
    let spare = h / scale - 560.;
    if !layout.dock || !(110.0..=320.0).contains(&spare) {
        return None;
    }
    let top = (spare * 0.43).round();
    let lower = spare - top;
    let bottom_safe = (safe.bottom / scale).min(lower * 0.35);
    let inset = (safe.left / scale).min(180.0);
    Some((
        Rect::new(0., top * scale, width, 560. * scale),
        [top, lower, bottom_safe, inset],
    ))
}

#[test]
fn duo_layers_keep_the_entire_map_and_one_rail() {
    for (w, h, left, right, edge) in [
        (678., 466., 84., 0., 600.),
        (951., 669., 0., 84., 867.),
        (951., 669., 0., 0., 873.),
    ] {
        let safe = Insets {
            left,
            right,
            bottom: 34.,
            top: 0.,
        };
        let phone = phone_screen(w, h, safe, false, None, 52.).unwrap();
        let (map, [top, bottom, gesture, inset]) = expanded_view(phone, h, safe).unwrap();
        let scale = map.w / 960.;
        assert_eq!(map.right(), edge);
        assert!(map.right() <= phone.settings.x);
        assert!((map.h - 560. * scale).abs() < 1e-7);
        assert!((map.y - top * scale).abs() < 1e-7);
        assert!((h - map.bottom() - bottom * scale).abs() < 1e-7);
        assert!((inset * scale - left).abs() < 1e-7);
        assert!(map.y > 0. && bottom > gesture);
        assert!(map.y + (510. + bottom - gesture) * scale < h - safe.bottom);
    }
}
#[test]
fn ordinary_wide_phones_keep_existing_layout() {
    let safe = Insets {
        left: 47.,
        right: 47.,
        bottom: 21.,
        top: 0.,
    };
    let phone = phone_screen(844., 390., safe, false, None, 40.).unwrap();
    assert!(expanded_view(phone, 390., safe).is_none());
}

/// 展开时把 960×560 的可玩区按屏幕宽度等比排版，剩下的高度交给场景背景和菜单。
pub fn fullscreen_view(
    w: f64,
    h: f64,
    safe: Insets,
    status: Option<Rect>,
) -> Option<(Rect, [f64; 4])> {
    let scale = w / 960.;
    let extra = h / scale - 560.;
    if w <= h || !(56.0..=320.0).contains(&extra) {
        return None;
    }
    let top = (extra * 0.43).round();
    let bottom = extra - top;
    // 底部工具栏本身留有边距。只让原生手柄避开手势区，游戏底图和工具栏贴边。
    let gesture = 0.;
    // 系统可能在右上角保留遮挡区。只移动上方菜单，世界和底部工具栏不变。
    let right = status.map_or(safe.right, |r| safe.right.max(w - r.x + 4.));
    let camera = ((safe.left - right) / scale).clamp(-180., 180.);
    Some((
        Rect::new(0., top * scale, w, 560. * scale),
        [top, bottom, gesture, camera],
    ))
}

#[test]
fn fullscreen_reserves_only_obstructed_menu_space() {
    let safe = Insets {
        left: 0.,
        right: 0.,
        top: 0.,
        bottom: 34.,
    };
    let status = Rect::new(875., 0., 76., 160.);
    let (game, clear) = fullscreen_view(951., 669., safe, None).unwrap();
    let (same, covered) = fullscreen_view(951., 669., safe, Some(status)).unwrap();
    assert_eq!(game, same);
    assert_eq!(&clear[..3], &covered[..3]);
    assert_eq!(clear[3], 0.);
    assert!(951. + covered[3] * 951. / 960. <= status.x - 4.);
}

#[test]
fn fullscreen_keeps_world_scale_for_both_camera_sides() {
    for (w, h, left, right) in [
        (678., 466., 84., 0.),
        (951., 669., 0., 84.),
        (951., 669., 0., 0.),
    ] {
        let safe = Insets {
            left,
            right,
            top: 0.,
            bottom: 34.,
        };
        let (r, [top, bottom, gesture, camera]) = fullscreen_view(w, h, safe, None).unwrap();
        assert_eq!((r.x, r.right()), (0., w));
        let top_bar = top_controls(w, h, safe, r);
        assert_eq!(top_bar.pad.game, r);
        assert_eq!(top_bar.pad.mode, Mode::Overlay);
        assert_eq!(top_bar.settings.y, top_bar.pad.toggle.y);
        assert!(top_bar.settings.x >= left && top_bar.pad.toggle.right() < w - right);
        assert!(!top_bar.settings.overlaps(&top_bar.pad.toggle));
        for key in [
            top_bar.pad.up,
            top_bar.pad.down,
            top_bar.pad.left,
            top_bar.pad.right,
            top_bar.pad.space,
        ] {
            assert!(key.x >= left && key.right() <= w - right);
            assert!(key.y >= top_bar.settings.bottom() && key.bottom() <= h - safe.bottom);
        }
        assert!((r.h * 960. - w * 560.).abs() < 1e-6);
        assert!((r.bottom() + bottom * w / 960. - h).abs() < 1e-6);
        assert!(top > 0. && bottom > gesture);
        assert_eq!(gesture, 0.);
        assert!((r.y + (560. + bottom - gesture) * w / 960. - h).abs() < 1e-6);
        assert!((camera * w / 960. - (left - right)).abs() < 1e-6);
        assert!(fullscreen_view(h, w, safe, None).is_none());
    }
}

pub fn top_controls(w: f64, h: f64, safe: Insets, game: Rect) -> PhoneLayout {
    let x = safe.left.max(14.) + 6.;
    let y = safe.top + 2.;
    let settings = Rect::new(x, y, 44., 44.);
    let b = (h * 0.103).clamp(44., 58.);
    let bottom = h - safe.bottom - 52.;
    let left = safe.left.max(14.);
    PhoneLayout {
        dock: true,
        settings,
        pad: PadLayout {
            mode: Mode::Overlay,
            game,
            toggle: Rect::new(settings.right(), y, 44., 44.),
            up: Rect::new(left + b, bottom - 3. * b, b, b),
            down: Rect::new(left + b, bottom - b, b, b),
            left: Rect::new(left, bottom - 2. * b, b, b),
            right: Rect::new(left + 2. * b, bottom - 2. * b, b, b),
            space: Rect::new(w - safe.right.max(14.) - 2. * b, bottom - b, 2. * b, b),
        },
    }
}
