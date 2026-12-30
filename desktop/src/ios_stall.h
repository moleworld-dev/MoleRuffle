// 仅用于模拟器本地诊断。生产真机不编译，未开启时不创建队列、不写文件。
// 主线程只处理一个待确认的信号，监视线程不读取 UIKit、游戏对象或输入。
#import <Foundation/Foundation.h>
#import <stdatomic.h>
#import <unistd.h>

static atomic_ulong moleWatchGeneration;

void mole_sim_watch(bool foreground) {
    if (![[NSProcessInfo processInfo].environment[@"MOLE_SIM_WATCH"] isEqualToString:@"1"]) return;
    unsigned long generation = atomic_fetch_add(&moleWatchGeneration, 1) + 1;
    if (!foreground) return;
    NSString *file = [NSTemporaryDirectory() stringByAppendingPathComponent:
        [NSString stringWithFormat:@"mole-watch-%d", getpid()]];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        dispatch_semaphore_t reply = dispatch_semaphore_create(0);
        while (atomic_load(&moleWatchGeneration) == generation) {
            // 空闲轮次不写盘。只能有一个探针在途，防止一段停顿排入大量回调。
            usleep(50000);
            if (atomic_load(&moleWatchGeneration) != generation) break;
            dispatch_async(dispatch_get_main_queue(), ^{ dispatch_semaphore_signal(reply); });
            dispatch_time_t until = dispatch_time(DISPATCH_TIME_NOW, 160 * NSEC_PER_MSEC);
            if (dispatch_semaphore_wait(reply, until) == 0) continue;
            if (atomic_load(&moleWatchGeneration) != generation) break;
            @autoreleasepool {
                [@"pending" writeToFile:file atomically:YES encoding:NSUTF8StringEncoding error:NULL];
            }
            // 在收到主线程确认前不重复报警。恢复时立即撤掉信号，避免迟到的采样。
            dispatch_semaphore_wait(reply, DISPATCH_TIME_FOREVER);
            @autoreleasepool {
                [[NSFileManager defaultManager] removeItemAtPath:file error:NULL];
            }
        }
    });
}
