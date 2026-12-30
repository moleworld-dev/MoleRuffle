#import "ios_native.m"
@interface TestController : UIResponder<UIApplicationDelegate,UIWindowSceneDelegate>
@property(strong) UIWindow *window;
@end
@implementation TestController
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session options:(UISceneConnectionOptions *)options {
    self.window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
    self.window.rootViewController=[UIViewController new];[self.window makeKeyAndVisible];
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC),dispatch_get_main_queue(), ^{
        UIView *view=self.window.rootViewController.view;
        NSMutableArray *report = [NSMutableArray array];
        #define CHECK(label, cond) [report addObject:[NSString stringWithFormat:@"%@ %@",@label,(cond)?@"ok":@"FAIL"]]
        CHECK("initial",!mole_has_saved());

        CHECK("show",mole_login_show(view,"",true));
        MoleSignIn *form=objc_getAssociatedObject(view,&loginKey);
        CHECK("password-focus",form.password.isFirstResponder);
        CHECK("secure",form.password.secureTextEntry);
        CHECK("types",[form.password.textContentType isEqual:UITextContentTypePassword] && [form.username.textContentType isEqual:UITextContentTypeUsername]);
        [form hideKeyboard];
        CHECK("dismiss",!form.password.isFirstResponder);
        [form.username becomeFirstResponder];
        [form cancelEntry];
        CHECK("cancel",!form.username.isFirstResponder && form.action==-1);
        mole_login_end(view,false,false);
        CHECK("cancel-not-saved",!mole_has_saved());
        CHECK("open-account",mole_login_show(view,"QA",false));
        form=objc_getAssociatedObject(view,&loginKey);
        form.password.text=@"synthetic-only";
        [form confirmEntry];mole_login_end(view,false,true);
        CHECK("default-no-save",!mole_has_saved());
        CHECK("save",moleStore(@"QA", @"synthetic-only"));
        CHECK("update",moleStore(@"QA2", @"synthetic-only-2"));
        CHECK("saved",mole_has_saved());
        mole_login_show(view,"",true);
        form=objc_getAssociatedObject(view,&loginKey);
        [form quickEntry];
        CHECK("quick-fill",[form.username.text isEqual:@"QA2"] && [form.password.text isEqual:@"synthetic-only-2"]);
        form.username.text=@"other";
        [form.username sendActionsForControlEvents:UIControlEventEditingChanged];
        CHECK("clear-on-switch",!form.password.text.length);
        mole_login_end(view,false,false);
        mole_set_prefill(true);
        mole_login_show(view,"other",false);
        form=objc_getAssociatedObject(view,&loginKey);
        CHECK("do-not-replace",[form.username.text isEqual:@"other"] && !form.password.text.length);
        mole_login_end(view,false,false);
        mole_login_show(view,"QA2",true);
        form=objc_getAssociatedObject(view,&loginKey);
        CHECK("prefill",[form.password.text isEqual:@"synthetic-only-2"] && form.action==0);
        [form background:nil];
        CHECK("clear-on-background",form.action==-1 && !form.password.text.length);
        mole_login_end(view,false,false);
        CHECK("delete",mole_forget_saved() && !mole_has_saved());
        CHECK("prefill-disabled",!mole_prefill_enabled());
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC / 2),dispatch_get_main_queue(), ^{
            void *raw=(__bridge void *)view;
            mole_disconnect_present(raw);
            UIViewController *root=self.window.rootViewController;
            UIAlertController *alert=(UIAlertController *)root.presentedViewController;
            CHECK("disconnect-shown",[alert isKindOfClass:UIAlertController.class]);
            CHECK("disconnect-buttons",alert.actions.count==2);
            CHECK("disconnect-no-default-action",mole_disconnect_poll(raw)==0);
            mole_disconnect_present(raw);
            CHECK("disconnect-idempotent",alert==root.presentedViewController);
            mole_disconnect_cancel(raw);
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC / 2),dispatch_get_main_queue(), ^{
                CHECK("disconnect-cleared",!root.presentedViewController && mole_disconnect_poll(raw)==0);
                [report writeToFile:[NSHomeDirectory() stringByAppendingPathComponent:@"Documents/test.plist"] atomically:YES];
            });
        });
    });
}
@end
int main(int argc,char **argv) { @autoreleasepool {return UIApplicationMain(argc,argv,nil,NSStringFromClass(TestController.class));} }
