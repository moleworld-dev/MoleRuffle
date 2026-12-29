//! iOS 屏幕虚拟手柄:左下方向键(↑↓←→)+ 右下空格 + 切换钮，Duo 横屏时入口在顶部。
//!
//! 摩尔庄园靠方向键走路、空格交互。iOS 真机无实体键盘,故叠一层原生 UILabel 按钮。
//! 复用 `ios_textbar` 同法:**非交互**叠层(userInteractionEnabled=false,触摸穿透回 winit),
//! 由 lib.rs 的 Touch 处理按坐标命中 → 按下发 KeyDown、抬起发 KeyUp(支持按住持续走 + 多指)。
//! 官服方屏优先重排原生游戏菜单，主动展开手柄时再给方向键和空格留位置。

use objc2::rc::Retained;
use objc2_foundation::{CGPoint, CGRect, CGSize, MainThreadMarker, NSString};
use objc2_ui_kit::{NSTextAlignment, UIColor, UIFont, UILabel, UIView};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::keymap::GamepadKey;
use crate::pad_layout;

unsafe extern "C" {
    fn mole_keyboard_overlap(panel: *const UIView) -> f64;
    fn mole_take_layout_change(panel: *const UIView) -> bool;
    fn mole_corner_radius(parent: *const UIView) -> f64;
    fn mole_status_region(parent: *const UIView) -> CGRect;
    fn mole_update_menu(parent: *const UIView, anchor: CGRect, hidden: bool, pad_open: bool);
    fn mole_take_menu(parent: *const UIView) -> i32;
    fn mole_prepare_rail(parent: *const UIView);
    fn mole_update_rail(parent: *const UIView, frame: CGRect, game: CGRect, hidden: bool);
}

fn to_cg(r: pad_layout::Rect) -> CGRect {
    CGRect {
        origin: CGPoint { x: r.x, y: r.y },
        size: CGSize {
            width: r.w,
            height: r.h,
        },
    }
}

/// 命中结果:方向/空格键,或切换钮。
#[derive(Clone, Copy, PartialEq)]
pub enum GamepadHit {
    Key(GamepadKey),
    /// 十字区(四个箭头的外接矩形,含斜角):方向由 `pad_layout::dpad_dirs` 按触点位置算。
    DPad,
    Toggle,
    Settings,
}

/// 一个按钮的标签 + 其命中目标。
struct Btn {
    hit: GamepadHit,
    label: Retained<UILabel>,
}

pub struct GamePad {
    /// 方向键 + 空格面板(整体显隐)。
    phone: bool,
    keyboard: f64,
    panel: Retained<UIView>,
    /// 切换钮(常驻显示)。
    _toggle: Retained<UILabel>,
    settings: Retained<UILabel>,
    preference: Option<bool>,
    game_frame: CGRect,
    row_keys: bool,
    settings_rect: Option<pad_layout::Rect>,
    pub stage: Option<[f64; 4]>,
    pub hud: Option<[f64; 4]>,
    rail_frame: Option<CGRect>,
    menu: Option<CGRect>,
    /// 面板内按钮(方向/空格)。
    pad_btns: Vec<Btn>,
    /// 切换钮命中矩形(物理像素)。
    toggle_rect: (f64, f64, f64, f64),
    /// 面板内按钮命中矩形(物理像素):(hit, x0, y0, x1, y1)。
    pad_rects: Vec<(GamepadHit, f64, f64, f64, f64)>,
    /// 十字区(四个箭头的外接矩形,物理像素)。
    dpad_area: pad_layout::Rect,
    /// 面板是否可见。
    visible: bool,
}

fn make_label(mtm: MainThreadMarker, text: &str, sz: f64, bg: &UIColor) -> Retained<UILabel> {
    let label = unsafe { UILabel::new(mtm) };
    let white = unsafe { UIColor::whiteColor() };
    let font = unsafe { UIFont::boldSystemFontOfSize(sz) };
    unsafe {
        label.setText(Some(&NSString::from_str(text)));
        label.setTextColor(Some(&white));
        label.setTextAlignment(NSTextAlignment::Center);
        label.setFont(Some(&font));
        label.setUserInteractionEnabled(false);
    }
    label.setBackgroundColor(Some(bg));
    // UILabel 的底色由底层 CALayer 绘制。
    unsafe {
        let layer: *mut objc2::runtime::AnyObject = objc2::msg_send![&*label, layer];
        let _: () = objc2::msg_send![layer, setCornerRadius: 12.0_f64];
        let _: () = objc2::msg_send![layer, setMasksToBounds: true];
    }
    label
}

impl GamePad {
    pub fn new(window: &Window) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let handle = window.window_handle().ok()?;
        let RawWindowHandle::UiKit(h) = handle.as_raw() else {
            return None;
        };
        // SAFETY: winit 保证窗口存活期间该指针是有效 UIView。
        let ui_view: &UIView = unsafe { &*(h.ui_view.as_ptr() as *const UIView) };

        // Metal 是独立子图层，插在索引零会被交换链盖住。在手柄之前追加背景。
        unsafe { mole_prepare_rail(ui_view) };
        let bg = unsafe { UIColor::colorWithRed_green_blue_alpha(0.05, 0.22, 0.33, 0.91) };

        // 面板(铺整屏的非交互容器,内部按绝对屏幕坐标放按钮;触摸穿透)。
        let panel = unsafe { UIView::new(mtm) };
        panel.setHidden(true);
        unsafe { panel.setUserInteractionEnabled(false) };

        let mut pad_btns = Vec::new();
        for (hit, glyph, sz) in [
            (GamepadHit::Key(GamepadKey::Up), "↑", 30.0),
            (GamepadHit::Key(GamepadKey::Down), "↓", 30.0),
            (GamepadHit::Key(GamepadKey::Left), "←", 30.0),
            (GamepadHit::Key(GamepadKey::Right), "→", 30.0),
            (GamepadHit::Key(GamepadKey::Space), "空格", 20.0),
        ] {
            let label = make_label(mtm, glyph, sz, &bg);
            unsafe { panel.addSubview(&label) };
            pad_btns.push(Btn { hit, label });
        }
        unsafe { ui_view.addSubview(&panel) };

        // 切换钮(常驻,稍亮)。
        let tg_bg = unsafe { UIColor::colorWithRed_green_blue_alpha(0.05, 0.22, 0.33, 0.90) };
        let toggle = make_label(mtm, "⌨", 24.0, &tg_bg);
        unsafe { ui_view.addSubview(&toggle) };

        let settings = make_label(mtm, "⚙", 28.0, &tg_bg);
        settings.setHidden(true);
        unsafe { ui_view.addSubview(&settings) };
        Some(Self {
            preference: match std::env::var("MOLE_PAD_OPEN").as_deref() {
                Ok("1") => Some(true),
                Ok("0") => Some(false),
                _ => None,
            },
            game_frame: CGRect::default(),
            row_keys: false,
            phone: objc2_ui_kit::UIDevice::currentDevice(mtm).userInterfaceIdiom()
                == objc2_ui_kit::UIUserInterfaceIdiom::Phone,
            settings,
            settings_rect: None,
            stage: None,
            hud: None,
            keyboard: 0.,
            rail_frame: None,
            menu: None,
            panel,
            _toggle: toggle.clone(),
            pad_btns,
            toggle_rect: (0.0, 0.0, 0.0, 0.0),
            pad_rects: Vec::new(),
            dpad_area: pad_layout::Rect::default(),
            visible: false,
        })
    }

    /// 按屏幕逻辑尺寸 + 安全区布局,算出各按钮 frame(逻辑点)与命中矩形(物理像素)。
    ///
    /// 手机优先使用右侧栏，iPad 放进底栏，超宽屏放进
    /// 左右黑边、普通手机保持旧的角落叠放。**每次屏幕尺寸变化都要重新调用**(折叠/展开、
    /// 旋转),否则按钮和命中区会停在旧屏幕的坐标上。返回选中的模式,便于记日志。
    pub fn layout(
        &mut self,
        screen_w: f64,
        screen_h: f64,
        scale: f64,
        safe: pad_layout::Insets,
        force_overlay: bool,
        opacity: f64,
    ) -> pad_layout::Mode {
        let layers = self.phone
            && std::env::var("MOLE_SWF_HUD").as_deref() != Ok("0")
            && moleruffle_core::server::selected().id == moleruffle_core::server::OFFICIAL.id;
        let full = (layers && std::env::var("MOLE_FULLSCREEN").as_deref() != Ok("0"))
            .then(|| pad_layout::fullscreen_view(screen_w, screen_h, safe))
            .flatten();
        let rail = (self.phone
            && full.is_none()
            && !force_overlay
            && std::env::var("MOLE_RIGHT_RAIL").as_deref() != Ok("0"))
        .then(|| {
            let status = self.panel.superview().and_then(|parent| {
                let r = unsafe { mole_status_region(&*parent) };
                (r.size.width > 0.0).then(|| {
                    pad_layout::Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height)
                })
            });
            let radius = self
                .panel
                .superview()
                .map_or(0.0, |parent| unsafe { mole_corner_radius(&*parent) });
            pad_layout::phone_screen(
                screen_w,
                screen_h,
                safe,
                self.preference.unwrap_or(false),
                status,
                radius,
            )
        })
        .flatten();
        let layered = rail.filter(|r| r.dock && layers);
        self.visible = self
            .preference
            .unwrap_or(layered.is_none() && rail.is_some_and(|r| r.dock));
        self.panel.setHidden(!self.visible);
        let rail = if let Some((game, _)) = full {
            Some(pad_layout::top_controls(screen_w, screen_h, safe, game))
        } else {
            rail
        };
        let l = rail
            .map(|r| r.pad)
            .unwrap_or_else(|| pad_layout::compute_with(screen_w, screen_h, safe, force_overlay));
        let view = full.or_else(|| {
            layered
                .filter(|_| !self.visible)
                .and_then(|r| pad_layout::expanded_view(r, screen_h, safe))
        });
        self.hud = view.map(|v| v.1);
        self.game_frame = to_cg(view.map_or(l.game, |(g, _)| {
            pad_layout::Rect::new(0., 0., g.w, screen_h)
        }));
        self.row_keys = l.up.y == l.down.y;
        self.stage = rail.map(|r| {
            let g = view.map_or(r.pad.game, |v| v.0);
            [
                g.x / screen_w,
                g.y / screen_h,
                g.w / screen_w,
                g.h / screen_h,
            ]
        });
        self.menu = rail.filter(|_| full.is_some()).map(|r| to_cg(r.settings));
        self.rail_frame = rail.filter(|_| self.menu.is_none()).map(|r| {
            let first = r.settings;
            let last = if self.visible && !r.dock {
                l.space
            } else {
                l.toggle
            };
            to_cg(pad_layout::Rect::new(
                first.x,
                first.y,
                last.right() - first.x,
                last.bottom() - first.y,
            ))
        });
        self.cover_rail(false);
        let ink = unsafe {
            UIColor::colorWithRed_green_blue_alpha(
                0.01,
                0.08,
                0.16,
                if rail.is_some() { 0.22 } else { 0.82 },
            )
        };
        for label in [&self.settings, &self._toggle] {
            label.setBackgroundColor(Some(&ink));
            unsafe {
                let layer: *mut objc2::runtime::AnyObject = objc2::msg_send![&**label, layer];
                let radius = if rail.is_some() {
                    l.toggle.h.min(l.toggle.w) / 2.0
                } else {
                    12.0
                };
                let _: () = objc2::msg_send![layer, setCornerRadius: radius];
            }
        }
        self.show_pressed(&[]);
        unsafe {
            self.settings
                .setFont(Some(&UIFont::boldSystemFontOfSize(if full.is_some() {
                    22.
                } else {
                    28.
                })));
        }
        self.settings.setHidden(rail.is_none() || self.menu.is_some());
        self.settings_rect = rail.filter(|_| self.menu.is_none()).map(|r| {
            self.settings.setFrame(to_cg(r.settings));
            let b = r.settings;
            pad_layout::Rect::new(b.x * scale, b.y * scale, b.w * scale, b.h * scale)
        });
        unsafe {
            self._toggle
                .setText(Some(&NSString::from_str(if self.visible {
                    "收起"
                } else {
                    "手柄"
                })));
            self._toggle
                .setFont(Some(&UIFont::boldSystemFontOfSize(16.0)));
            for b in &self.pad_btns {
                if matches!(b.hit, GamepadHit::Key(GamepadKey::Space)) {
                    b.label
                        .setFont(Some(&UIFont::boldSystemFontOfSize(if rail.is_some() {
                            16.0
                        } else {
                            20.0
                        })));
                }
            }
        }
        // 不透明度只作用于方向键 / 空格面板;切换钮保持清晰,免得找不到。
        unsafe { self.panel.setAlpha(opacity.clamp(0.2, 1.0)) };
        self.pad_rects.clear();
        for btn in &self.pad_btns {
            let r = match btn.hit {
                GamepadHit::Key(GamepadKey::Up) => l.up,
                GamepadHit::Key(GamepadKey::Down) => l.down,
                GamepadHit::Key(GamepadKey::Left) => l.left,
                GamepadHit::Key(GamepadKey::Right) => l.right,
                _ => l.space,
            };
            btn.label.setFrame(to_cg(r));
            self.pad_rects.push((
                btn.hit,
                r.x * scale,
                r.y * scale,
                r.right() * scale,
                r.bottom() * scale,
            ));
        }
        let (x0, y0) = (l.left.x.min(l.up.x), l.up.y.min(l.left.y));
        let (x1, y1) = (
            l.right.right().max(l.up.right()),
            l.down.bottom().max(l.left.bottom()),
        );
        self.dpad_area =
            pad_layout::Rect::new(x0 * scale, y0 * scale, (x1 - x0) * scale, (y1 - y0) * scale);
        self._toggle.setFrame(to_cg(l.toggle));
        self.toggle_rect = (
            l.toggle.x * scale,
            l.toggle.y * scale,
            l.toggle.right() * scale,
            l.toggle.bottom() * scale,
        );
        l.mode
    }

    /// 只在按键集合或布局变化时更新，斜走时两个方向同时高亮。
    pub fn show_pressed(&self, keys: &[GamepadKey]) {
        let dock = self.rail_frame.is_some();
        let normal = unsafe { UIColor::colorWithRed_green_blue_alpha(0.05, 0.22, 0.33, 0.91) };
        let key = unsafe { UIColor::colorWithRed_green_blue_alpha(0.21, 0.38, 0.47, 1.0) };
        let accent = unsafe { UIColor::colorWithRed_green_blue_alpha(0.05, 0.49, 0.50, 1.0) };
        let active = unsafe { UIColor::colorWithRed_green_blue_alpha(0.08, 0.63, 0.84, 1.0) };
        for btn in &self.pad_btns {
            let GamepadHit::Key(k) = btn.hit else {
                continue;
            };
            let bg = if keys.contains(&k) {
                &active
            } else if !dock {
                &normal
            } else if k == GamepadKey::Space {
                &accent
            } else {
                &key
            };
            btn.label.setBackgroundColor(Some(bg));
        }
    }

    /// 十字区(物理像素)。
    pub fn dpad_area(&self) -> pad_layout::Rect {
        self.dpad_area
    }

    fn cover_rail(&self, covered: bool) {
        if let Some(parent) = self.panel.superview() {
            unsafe {
                mole_update_rail(
                    &*parent,
                    self.rail_frame.unwrap_or_default(),
                    self.game_frame,
                    covered || self.rail_frame.is_none(),
                )
            };
        }
    }

    pub fn keyboard_change(&mut self) -> Option<f64> {
        let overlap = if self.hud.is_some() && self.game_frame.size.width > 0. {
            (unsafe { mole_keyboard_overlap(&*self.panel) } * 960. / self.game_frame.size.width)
                .round()
        } else {
            0.
        };
        if overlap == self.keyboard {
            return None;
        }
        self.keyboard = overlap;
        Some(overlap)
    }

    pub fn take_layout_change(&self) -> bool {
        unsafe { mole_take_layout_change(&*self.panel) }
    }

    pub fn set_covered(&self, covered: bool) {
        self.cover_rail(covered);
        self.panel.setHidden(covered || !self.visible);
        self.settings
            .setHidden(covered || self.settings_rect.is_none());
        self._toggle.setHidden(covered || self.menu.is_some());
        if let Some(parent) = self.panel.superview() {
            unsafe {
                mole_update_menu(&*parent, self.menu.unwrap_or_default(), covered || self.menu.is_none(), self.visible);
            }
        }
    }

    pub fn take_menu(&self) -> Option<GamepadHit> {
        self.menu?;
        let parent = self.panel.superview()?;
        match unsafe { mole_take_menu(&*parent) } {
            1 => Some(GamepadHit::Settings),
            2 => Some(GamepadHit::Toggle),
            _ => None,
        }
    }

    pub fn toggle(&mut self) {
        self.visible = !self.visible;
        self.preference = Some(self.visible);
        self.panel.setHidden(!self.visible);
    }

    /// 命中测试(物理像素)。切换钮恒可命中;方向/空格仅面板可见时命中。
    pub fn hit_test(&self, x: f64, y: f64) -> Option<GamepadHit> {
        if self
            .settings_rect
            .is_some_and(|b| x >= b.x && x < b.right() && y >= b.y && y < b.bottom())
        {
            return Some(GamepadHit::Settings);
        }
        let (tx0, ty0, tx1, ty1) = self.toggle_rect;
        if self.menu.is_none() && x >= tx0 && x <= tx1 && y >= ty0 && y <= ty1 {
            return Some(GamepadHit::Toggle);
        }
        if !self.visible {
            return None;
        }
        let d = self.dpad_area;
        if !self.row_keys && x >= d.x && x <= d.right() && y >= d.y && y <= d.bottom() {
            return Some(GamepadHit::DPad);
        }
        self.pad_rects
            .iter()
            .find(|(_, x0, y0, x1, y1)| x >= *x0 && x <= *x1 && y >= *y0 && y <= *y1)
            .map(|(hit, ..)| *hit)
    }
}
