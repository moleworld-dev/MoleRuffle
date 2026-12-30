#import <Foundation/Foundation.h>
#import <objc/runtime.h>
#include <assert.h>

// 提供弹窗使用的 UIKit 接口。点击时先让控制器离开窗口，以覆盖结果尚未轮询的间隙。
enum { UIAlertActionStyleDefault, UIAlertActionStyleCancel, UIAlertControllerStyleAlert,
       UISceneActivationStateForegroundActive, UISceneActivationStateBackground };
@interface UIAlertAction : NSObject
@property(copy) NSString *title;
@property(copy) void (^handler)(UIAlertAction *);
@property int style;
@end
@implementation UIAlertAction
+ (instancetype)actionWithTitle:(NSString *)title style:(int)style handler:(void (^)(UIAlertAction *))handler {
    UIAlertAction *action = [self new];
    action.title = title;
    action.style = style;
    action.handler = handler;
    return action;
}
@end

@class UIWindow;
@interface UIView : NSObject
@property(weak) UIWindow *window;
@end
@implementation UIView @end

@interface UIViewController : NSObject
@property(strong) UIView *viewIfLoaded;
@property(strong) UIViewController *presentedViewController;
@property(weak) UIViewController *presentingViewController;
@property BOOL isBeingDismissed, isBeingPresented;
@property(strong) id transitionCoordinator;
@property unsigned presentations;
@end
@implementation UIViewController
- (void)presentViewController:(UIViewController *)other animated:(BOOL)animated completion:(void (^)(void))done {
    assert(!self.presentedViewController);
    self.presentations++;
    self.presentedViewController = other;
    other.presentingViewController = self;
    if (done) done();
}
- (void)dismissViewControllerAnimated:(BOOL)animated completion:(void (^)(void))done {
    assert(self.presentingViewController && !self.presentedViewController);
    self.presentingViewController.presentedViewController = nil;
    self.presentingViewController = nil;
    if (done) done();
}
@end

@interface UIAlertController : UIViewController
@property(strong) NSMutableDictionary<NSString *, UIAlertAction *> *actions;
@end
@implementation UIAlertController
+ (instancetype)alertControllerWithTitle:(NSString *)title message:(NSString *)message preferredStyle:(int)style {
    assert(title.length && message.length && style == UIAlertControllerStyleAlert);
    UIAlertController *alert = [self new];
    alert.actions = [NSMutableDictionary dictionary];
    return alert;
}
- (void)addAction:(UIAlertAction *)action { self.actions[action.title] = action; }
- (void)tap:(NSString *)title {
    UIAlertAction *button = self.actions[title];
    assert(button && self.actions.count == 2);
    [self dismissViewControllerAnimated:NO completion:nil];
    button.handler(button);
}
@end

@interface UIWindowScene : NSObject
@property int activationState;
@end
@implementation UIWindowScene @end
@interface UIWindow : NSObject
@property(strong) UIWindowScene *windowScene;
@property(strong) UIViewController *rootViewController;
@end
@implementation UIWindow @end

static char loginKey;
#import "Disconnect.inc"

int main(void) { @autoreleasepool {
    UIView *view = [UIView new];
    void *v = (__bridge void *)view;
    UIWindow *window = [UIWindow new];
    UIViewController *root = window.rootViewController = [UIViewController new];
    root.viewIfLoaded = view;
    mole_disconnect_present(NULL);
    mole_disconnect_cancel(NULL);
    assert(!mole_disconnect_poll(NULL));
    mole_disconnect_present(v);
    assert(!mole_disconnect_poll(v));
    view.window = window;
    window.windowScene = [UIWindowScene new];
    window.windowScene.activationState = UISceneActivationStateBackground;
    mole_disconnect_present(v);
    assert(!root.presentations);
    window.windowScene.activationState = UISceneActivationStateForegroundActive;
    NSObject *form = [NSObject new];
    objc_setAssociatedObject(view, &loginKey, form, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    mole_disconnect_present(v);
    mole_disconnect_cancel(v);
    assert(!root.presentations && objc_getAssociatedObject(view, &loginKey) == form);
    objc_setAssociatedObject(view, &loginKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    UIViewController *other = [UIViewController new];
    [root presentViewController:other animated:NO completion:nil];
    mole_disconnect_present(v);
    mole_disconnect_cancel(v);
    assert(root.presentedViewController == other);
    [other dismissViewControllerAnimated:NO completion:nil];

    @autoreleasepool {
        // 模拟 UIKit 在用户未做选择时从窗口移除弹窗。
        mole_disconnect_present(v);
        assert(root.presentedViewController);
        [root.presentedViewController dismissViewControllerAnimated:NO completion:nil];
    }
    assert(!mole_disconnect_poll(v));
    for (int i = 0; i < 100; i++) mole_disconnect_present(v);
    UIAlertController *alert = (id)root.presentedViewController;
    assert(alert && root.presentations == 3 && !mole_disconnect_poll(v));
    UIView *second = [UIView new];
    second.window = window;
    mole_disconnect_cancel((__bridge void *)second);
    assert(root.presentedViewController == alert);
    assert(alert.actions[@"暂时关闭"].style == UIAlertActionStyleCancel);
    UIAlertAction *close = alert.actions[@"暂时关闭"];
    [alert dismissViewControllerAnimated:NO completion:nil];
    // 系统完成移除与调用按钮回调之间，游戏主循环也可能再次尝试展示。
    mole_disconnect_present(v);
    assert(!root.presentedViewController);
    close.handler(close);
    mole_disconnect_present(v);
    assert(!root.presentedViewController && mole_disconnect_poll(v) == 2 && !mole_disconnect_poll(v));

    mole_disconnect_present(v);
    alert = (id)root.presentedViewController;
    UIAlertAction *late = alert.actions[@"返回登录页"];
    assert(late && late.style == UIAlertActionStyleDefault);
    mole_disconnect_cancel(v);
    mole_disconnect_cancel(v);
    assert(!root.presentedViewController);
    mole_disconnect_present(v);
    late.handler(late);
    assert(!mole_disconnect_poll(v));
    alert = (id)root.presentedViewController;
    [alert tap:@"返回登录页"];
    assert(mole_disconnect_poll(v) == 1 && !mole_disconnect_poll(v));

    mole_disconnect_present(v);
    [(UIAlertController *)root.presentedViewController tap:@"返回登录页"];
    mole_disconnect_cancel(v);
    assert(!mole_disconnect_poll(v));
    __weak UIAlertController *released;
    for (int i = 0; i < 100; i++) {
        @autoreleasepool {
            mole_disconnect_present(v);
            released = (id)root.presentedViewController;
            assert(released);
            mole_disconnect_cancel(v);
        }
        assert(!released && !root.presentedViewController);
    }
    puts("断线提示回调、取消、幂等和释放测试通过");
    return 0;
} }
