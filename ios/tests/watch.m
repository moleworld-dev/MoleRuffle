// 用相同的前台监视器验证现场采样。仅测试程序会故意阻塞。
#import "ios_stall.h"

__attribute__((noinline)) static void model_long_task(void) {
    usleep(1640000);
    __asm__ volatile("" ::: "memory");
}

int main(void) {
    @autoreleasepool {
        puts(NSTemporaryDirectory().fileSystemRepresentation);
        fflush(stdout);
        mole_sim_watch(true);
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 300 * NSEC_PER_MSEC),
                       dispatch_get_main_queue(), ^{
            mole_sim_watch(false);
            usleep(360000);
            mole_sim_watch(true);
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 200 * NSEC_PER_MSEC),
                           dispatch_get_main_queue(), ^{
                model_long_task();
                dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 250 * NSEC_PER_MSEC),
                               dispatch_get_main_queue(), ^{
                    mole_sim_watch(false);
                    CFRunLoopStop(CFRunLoopGetMain());
                });
            });
        });
        CFRunLoopRun();
    }
}
