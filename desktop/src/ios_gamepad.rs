//! iOS 屏幕虚拟手柄:左下方向键(↑↓←→)+ 右下空格 + 右下角常驻"⌨"切换钮。
//!
//! 摩尔庄园靠方向键走路、空格交互。iOS 真机无实体键盘,故叠一层原生 UILabel 按钮。
//! 复用 `ios_textbar` 同法:**非交互**叠层(userInteractionEnabled=false,触摸穿透回 winit),
//! 由 lib.rs 的 Touch 处理按坐标命中 → 按下发 KeyDown、抬起发 KeyUp(支持按住持续走 + 多指)。
//! 切换钮常驻;方向键/空格面板默认隐藏,点切换钮显示/隐藏。

use objc2::rc::Retained;
use objc2_foundation::{CGPoint, CGRect, CGSize, MainThreadMarker, NSString};
use objc2_ui_kit::{NSTextAlignment, UIColor, UIFont, UILabel, UIView};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::keymap::GamepadKey;
use crate::pad_layout;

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
    panel: Retained<UIView>,
    /// 切换钮(常驻显示)。
    _toggle: Retained<UILabel>,
    settings: Retained<UILabel>,
    settings_rect: Option<pad_layout::Rect>,
    pub stage: Option<[f64; 4]>,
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

        let bg = unsafe { UIColor::colorWithRed_green_blue_alpha(0.10, 0.10, 0.14, 0.55) };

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
        let tg_bg = unsafe { UIColor::colorWithRed_green_blue_alpha(0.16, 0.16, 0.22, 0.85) };
        let toggle = make_label(mtm, "⌨", 24.0, &tg_bg);
        unsafe { ui_view.addSubview(&toggle) };

        let settings = make_label(mtm, "⚙", 28.0, &tg_bg);
        settings.setHidden(true);
        unsafe { ui_view.addSubview(&settings) };
        Some(Self {
            phone: objc2_ui_kit::UIDevice::currentDevice(mtm).userInterfaceIdiom()
                == objc2_ui_kit::UIUserInterfaceIdiom::Phone,
            settings,
            settings_rect: None,
            stage: None,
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
    /// 位置由 [`crate::pad_layout::compute`] 决定:折叠屏展开 / iPad 放进底栏、超宽屏放进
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
        let rail = (self.phone
            && !force_overlay
            && std::env::var("MOLE_RIGHT_RAIL").as_deref() != Ok("0"))
        .then(|| pad_layout::phone(screen_w, screen_h, safe, self.visible))
        .flatten();
        let l = rail
            .map(|r| r.pad)
            .unwrap_or_else(|| pad_layout::compute_with(screen_w, screen_h, safe, force_overlay));
        self.stage = rail.map(|r| {
            let g = r.pad.game;
            [
                g.x / screen_w,
                g.y / screen_h,
                g.w / screen_w,
                g.h / screen_h,
            ]
        });
        self.settings.setHidden(rail.is_none());
        self.settings_rect = rail.map(|r| {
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

    /// 十字区(物理像素)。
    pub fn dpad_area(&self) -> pad_layout::Rect {
        self.dpad_area
    }

    pub fn set_covered(&self, covered: bool) {
        self.panel.setHidden(covered || !self.visible);
        self.settings
            .setHidden(covered || self.settings_rect.is_none());
        self._toggle.setHidden(covered);
    }

    pub fn toggle(&mut self) {
        self.visible = !self.visible;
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
        if x >= tx0 && x <= tx1 && y >= ty0 && y <= ty1 {
            return Some(GamepadHit::Toggle);
        }
        if !self.visible {
            return None;
        }
        let d = self.dpad_area;
        if x >= d.x && x <= d.right() && y >= d.y && y <= d.bottom() {
            return Some(GamepadHit::DPad);
        }
        self.pad_rects
            .iter()
            .find(|(_, x0, y0, x1, y1)| x >= *x0 && x <= *x1 && y >= *y0 && y <= *y1)
            .map(|(hit, ..)| *hit)
    }
}
