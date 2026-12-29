#import <UIKit/UIKit.h>
#import <objc/runtime.h>
#import "ios_credentials.h"

// 玻璃只覆盖操作区，不复制游戏表面。触摸仍由原有命中逻辑统一处理。
static char railKey, surroundKey;

double mole_corner_radius(UIView *parent) {
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 260000
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunguarded-availability-new"
    if ([parent.window respondsToSelector:@selector(effectiveRadiusForCorner:)]) {
        CGFloat radius = [parent.window effectiveRadiusForCorner:UIRectCornerTopLeft];
        if (radius > 0) return radius;
    }
#pragma clang diagnostic pop
#endif
    // 只在贴左上角的近方形手机布局使用，模拟器窗口可能无显式圆角配置。
    return 60;
}

// 27.1 起，右上角的系统元素会单独报告占用范围，frame 已包含交互边距。
CGRect mole_status_region(UIView *parent) {
    CGRect result = CGRectNull;
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 270100
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunguarded-availability-new"
    if ([parent respondsToSelector:@selector(reservedRegionsOfKind:)]) {
        UIViewReservedRegionKind *kind = [UIViewReservedRegionKind occlusionRegionKind];
        for (UIViewReservedRegion *region in [parent reservedRegionsOfKind:kind]) {
            CGRect frame = CGRectIntersection(parent.bounds, region.frame);
            if (!CGRectIsEmpty(frame) && CGRectGetMinX(frame) >= parent.bounds.size.width * 0.7 &&
                CGRectGetMinY(frame) <= parent.bounds.size.height * 0.25) {
                result = CGRectUnion(result,frame);
            }
        }
    }
#pragma clang diagnostic pop
#endif
    return CGRectIsNull(result) ? CGRectZero : result;
}

// 首帧和开合时，安全区有时比窗口尺寸晚一轮到达。观察 UIKit 布局变化，
// 下一次事件循环再交给 Rust 同步改舞台和命中，避免在布局回调中重入播放器。
@interface MoleSurround : UIView
@property(nonatomic) CGRect lastStatus;
@property(nonatomic) UIEdgeInsets lastInsets;
@property(nonatomic) BOOL dirty;
@end

@implementation MoleSurround
- (void)layoutSubviews {
    [super layoutSubviews];
    CGRect status = mole_status_region(self);
    UIEdgeInsets insets = self.safeAreaInsets;
    if (!CGRectEqualToRect(status, self.lastStatus) || !UIEdgeInsetsEqualToEdgeInsets(insets,self.lastInsets)) {
        self.lastStatus = status;
        self.lastInsets = insets;
        self.dirty = YES;
    }
}
- (void)safeAreaInsetsDidChange {
    [super safeAreaInsetsDidChange];
    [self setNeedsLayout];
}
@end

bool mole_take_layout_change(UIView *panel) {
    MoleSurround *surround = objc_getAssociatedObject(panel.superview, &surroundKey);
    if (!surround.dirty) return false;
    surround.dirty = NO;
    return true;
}

double mole_keyboard_overlap(UIView *panel) {
    UIView *view = panel.superview;
    if (!view) return 0;
    CGRect keyboard = CGRectIntersection(view.bounds, view.keyboardLayoutGuide.layoutFrame);
    if (CGRectIsEmpty(keyboard) || keyboard.size.height <= view.safeAreaInsets.bottom + 1) return 0;
    return CGRectGetMaxY(view.bounds) - CGRectGetMinY(keyboard);
}

void mole_prepare_rail(UIView *parent) {
    MoleSurround *surround = [[MoleSurround alloc] initWithFrame:parent.bounds];
    surround.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    surround.userInteractionEnabled = NO;
    surround.hidden = YES;
    surround.backgroundColor = [UIColor colorWithRed:0.085 green:0.21 blue:0.28 alpha:1.0];
    CAShapeLayer *mask = [CAShapeLayer layer];
    mask.fillRule = kCAFillRuleEvenOdd;
    surround.layer.mask = mask;
    [parent addSubview:surround];
    objc_setAssociatedObject(parent, &surroundKey, surround, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    UIVisualEffect *effect;
    // Rust 链接器不引入编译器的版本查询辅助库，按运行时类型检测该系统效果。
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 260000
    Class glassType = NSClassFromString(@"UIGlassEffect");
    if (glassType && [glassType respondsToSelector:@selector(effectWithStyle:)]) {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunguarded-availability-new"
        UIGlassEffect *glass = [UIGlassEffect effectWithStyle:UIGlassEffectStyleRegular];
        glass.tintColor = [UIColor colorWithRed:0.03 green:0.16 blue:0.24 alpha:0.35];
        effect = glass;
#pragma clang diagnostic pop
    } else
#endif
    {
        effect = [UIBlurEffect effectWithStyle:UIBlurEffectStyleSystemThinMaterialDark];
    }
    UIVisualEffectView *rail = [[UIVisualEffectView alloc] initWithEffect:effect];
    rail.userInteractionEnabled = NO;
    rail.hidden = YES;
    rail.clipsToBounds = YES;
    rail.layer.cornerCurve = kCACornerCurveContinuous;
    [parent addSubview:rail];
    objc_setAssociatedObject(parent, &railKey, rail, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

void mole_update_rail(UIView *parent, CGRect frame, CGRect game, bool hidden) {
    UIView *surround = objc_getAssociatedObject(parent, &surroundKey);
    surround.hidden = hidden;
    if (!hidden) {
        surround.frame = parent.bounds;
        UIBezierPath *path = [UIBezierPath bezierPathWithRect:surround.bounds];
        [path appendPath:[UIBezierPath bezierPathWithRect:game]];
        ((CAShapeLayer *)surround.layer.mask).path = path.CGPath;
    }
    UIVisualEffectView *rail = objc_getAssociatedObject(parent,&railKey);
    rail.hidden = hidden;
    if (hidden) return;
    rail.frame = CGRectInset(frame,-4,-5);
    rail.layer.cornerRadius = MIN(rail.frame.size.width,rail.frame.size.height) / 2;
}

// 系统密码管理器需要同时可见、带语义的原生 UITextField。只在确认填写时读取文本。
@interface MoleSignIn : UIView <UITextFieldDelegate>
@property(nonatomic,strong) UIView *card;
@property(nonatomic,strong) UITextField *username, *password;
@property(nonatomic,strong) UIButton *cancel, *apply;
@property(nonatomic,strong) UILabel *titleLabel;
@property(nonatomic,strong) UIButton *quick;
@property(nonatomic,strong) UISwitch *remember;
@property(nonatomic,copy) NSString *prefilledAccount;
@property(nonatomic,strong) UILabel *saveLabel;
@property(nonatomic) int action;
@end

@implementation MoleSignIn
- (UITextField *)fieldForPassword:(BOOL)secure {
    UITextField *field = [UITextField new];
    field.placeholder = secure ? @"密码" : @"淘米账号";
    field.accessibilityLabel = field.placeholder;
    field.borderStyle = UITextBorderStyleRoundedRect;
    field.font = [UIFont preferredFontForTextStyle:UIFontTextStyleBody];
    field.adjustsFontForContentSizeCategory = YES;
    field.autocapitalizationType = UITextAutocapitalizationTypeNone;
    field.autocorrectionType = UITextAutocorrectionTypeNo;
    field.spellCheckingType = UITextSpellCheckingTypeNo;
    field.smartQuotesType = UITextSmartQuotesTypeNo;
    field.smartDashesType = UITextSmartDashesTypeNo;
    field.secureTextEntry = secure;
    field.textContentType = secure ? UITextContentTypePassword : UITextContentTypeUsername;
    field.returnKeyType = secure ? UIReturnKeyDone : UIReturnKeyNext;
    field.delegate = self;
    [self.card addSubview:field];
    return field;
}
- (UIButton *)button:(NSString *)text action:(SEL)action {
    UIButton *b = [UIButton buttonWithType:UIButtonTypeSystem];
    [b setTitle:text forState:UIControlStateNormal];
    [b addTarget:self action:action forControlEvents:UIControlEventTouchUpInside];
    [self.card addSubview:b];
    return b;
}
- (instancetype)initWithFrame:(CGRect)frame {
    if ((self = [super initWithFrame:frame])) {
        self.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
        self.backgroundColor = [UIColor colorWithWhite:0 alpha:0.48];
        self.card = [UIView new];
        self.card.backgroundColor = UIColor.secondarySystemBackgroundColor;
        self.card.layer.cornerRadius = 18;
        self.card.layer.cornerCurve = kCACornerCurveContinuous;
        [self addSubview:self.card];
        self.username = [self fieldForPassword:NO];
        self.password = [self fieldForPassword:YES];
        [self.username addTarget:self action:@selector(accountEdited:) forControlEvents:UIControlEventEditingChanged];
        self.cancel = [self button:@"取消" action:@selector(cancelEntry)];
        self.apply = [self button:@"填入" action:@selector(confirmEntry)];
        self.titleLabel = [UILabel new];
        self.titleLabel.text = @"官方服 · mole.61.com";
        self.titleLabel.textAlignment = NSTextAlignmentCenter;
        self.titleLabel.font = [UIFont preferredFontForTextStyle:UIFontTextStyleHeadline];
        self.titleLabel.adjustsFontSizeToFitWidth = YES;
        [self.card addSubview:self.titleLabel];
        self.quick = [self button:@"快速填入" action:@selector(quickEntry)];
        self.quick.enabled = mole_has_saved();
        self.remember = [UISwitch new];
        self.remember.accessibilityLabel = @"记住官服账号与密码";
        [self.card addSubview:self.remember];
        self.saveLabel = [UILabel new];
        self.saveLabel.text = @"在此机记住密码";
        self.saveLabel.font = [UIFont systemFontOfSize:14];
        self.saveLabel.adjustsFontSizeToFitWidth = YES;
        [self.card addSubview:self.saveLabel];
        UIToolbar *tools = [UIToolbar new];
        [tools sizeToFit];
        tools.items = @[[[UIBarButtonItem alloc] initWithBarButtonSystemItem:UIBarButtonSystemItemFlexibleSpace target:nil action:nil],
            [[UIBarButtonItem alloc] initWithTitle:@"收起键盘" style:UIBarButtonItemStylePlain target:self action:@selector(hideKeyboard)]];
        self.username.inputAccessoryView = tools;
        self.password.inputAccessoryView = tools;
        [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(background:)
            name:UIApplicationDidEnterBackgroundNotification object:nil];
        [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(keyboardMoved:)
            name:UIKeyboardDidChangeFrameNotification object:nil];
    }
    return self;
}
- (void)keyboardMoved:(NSNotification *)note { [self setNeedsLayout]; }
- (void)layoutSubviews {
    [super layoutSubviews];
    CGRect safe = UIEdgeInsetsInsetRect(self.bounds, self.safeAreaInsets);
    CGRect kb = self.keyboardLayoutGuide.layoutFrame;
    CGFloat top = CGRectGetMinY(safe);
    CGFloat end = CGRectGetMaxY(safe);
    if (!CGRectIsEmpty(kb) && CGRectGetMinY(kb)>top) end = MIN(end, CGRectGetMinY(kb));
    BOOL compact = end-top < 212;
    CGFloat width = MIN(safe.size.width-16,compact ? 600 : 416);
    BOOL tight = end-top < 146;
    CGFloat height = compact ? (tight ? 96 : 144) : 196;
    self.card.frame = CGRectMake(CGRectGetMidX(safe)-width/2, top+MAX(0,(end-top-height)/2),width,height);
    self.cancel.frame = CGRectMake(4,0,64,44);
    self.apply.frame = CGRectMake(width-68,0,64,44);
    self.titleLabel.frame = CGRectMake(70,0,width-140,44);
    self.quick.hidden = self.remember.hidden = self.saveLabel.hidden = tight;
    self.quick.frame = CGRectMake(width-109,height-50,96,44);
    self.remember.frame = CGRectMake(12,height-43,51,31);
    self.saveLabel.frame = CGRectMake(72,height-50,width-186,44);
    CGFloat fieldWidth = compact ? (width-32)/2 : width-24;
    self.username.frame = CGRectMake(12,44,fieldWidth,44);
    self.password.frame = CGRectMake(compact ? width/2+4 : 12,compact ? 44 : 96,fieldWidth,44);
}
- (void)hideKeyboard {
    [self endEditing:YES];
    [self.window endEditing:YES];
}
- (void)background:(NSNotification *)note {
    // 真正进入后台才清空，系统 AutoFill/面容认证引起的短暂失活不清空。
    self.password.text = @"";
    [self cancelEntry];
}
- (void)touchesEnded:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    [self hideKeyboard];
}
- (void)accountEdited:(UITextField *)field {
    if (self.prefilledAccount && ![self.prefilledAccount isEqual:field.text]) {
        self.password.text = @"";
        self.prefilledAccount = nil;
    }
}
- (void)quickEntry {
    NSDictionary *item = moleLoad();
    NSString *name = item[(__bridge id)kSecAttrAccount];
    NSData *data = item[(__bridge id)kSecValueData];
    NSString *secret = data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
    if (!name.length || !secret.length) { self.titleLabel.text = @"无法读取本机账号"; return; }
    [self hideKeyboard];
    self.prefilledAccount = name;
    self.username.text = name;
    self.password.text = secret;
    self.remember.on = NO;
    self.titleLabel.text = @"确认后点填入";
}
- (void)cancelEntry { [self hideKeyboard]; self.action = -1; }
- (void)confirmEntry {
    [self hideKeyboard];
    if (!self.username.text.length) { self.titleLabel.text = @"请填写淘米账号"; return; }
    if (self.remember.on && !self.password.text.length) { self.titleLabel.text = @"请先填写密码"; return; }
    self.action = 1;
}
- (BOOL)textFieldShouldReturn:(UITextField *)field {
    if (field == self.username) [self.password becomeFirstResponder];
    else [self confirmEntry];
    return NO;
}
@end

// 所有调用都在 UIKit 主线程，表单只与当前窗口关联。
static char loginKey;
bool mole_login_show(UIView *view, const char *account, bool password) {
    if (!view.window || objc_getAssociatedObject(view,&loginKey)) return false;
    MoleSignIn *form = [[MoleSignIn alloc] initWithFrame:view.bounds];
    form.username.text = [NSString stringWithUTF8String:account];
    [view addSubview:form];
    objc_setAssociatedObject(view,&loginKey,form,OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    [form layoutIfNeeded];
    if (form.quick.enabled && mole_prefill_enabled()) {
        // 其他账号已在输入框中时不可自动替换。
        NSString *name = moleLoad()[(__bridge id)kSecAttrAccount];
        if (name.length && (!form.username.text.length || [name isEqual:form.username.text])) {
            [form quickEntry];
            if (form.password.text.length) return true;
        }
    }
    if ([(password ? form.password : form.username) becomeFirstResponder]) return true;
    [form removeFromSuperview];
    objc_setAssociatedObject(view,&loginKey,nil,OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return false;
}
int mole_login_action(UIView *view, const char **user, const char **password) {
    MoleSignIn *form = objc_getAssociatedObject(view,&loginKey);
    if (!form) return -1;
    if (form.action == 1) {
        *user = (form.username.text ?: @"").UTF8String;
        *password = (form.password.text ?: @"").UTF8String;
    }
    return form.action;
}
bool mole_login_end(UIView *view, bool retry, bool submitted) {
    MoleSignIn *form = objc_getAssociatedObject(view,&loginKey);
    if (retry) {
        form.action = 0;
        form.titleLabel.text = @"请检查账号或密码格式";
        return true;
    }
    if (submitted && form.remember.on && !moleStore(form.username.text,form.password.text)) {
        // 游戏此时已收到内容并归还焦点，提示必须独立于即将关闭的表单。
        UIAlertController *alert = [UIAlertController alertControllerWithTitle:@"未能保存密码"
            message:@"已填入游戏。本机钥匙串未更新。" preferredStyle:UIAlertControllerStyleAlert];
        [alert addAction:[UIAlertAction actionWithTitle:@"好" style:UIAlertActionStyleDefault handler:nil]];
        [view.window.rootViewController presentViewController:alert animated:YES completion:nil];
    }
    form.password.text = @"";
    form.username.text = @"";
    [form hideKeyboard];
    [form removeFromSuperview];
    objc_setAssociatedObject(view,&loginKey,nil,OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return false;
}
