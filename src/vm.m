// Narrow bridge to Apple's Objective-C framework. One helper owns one VM.
// No disk, network, shared host directories, input devices or saved state.
#import <Virtualization/Virtualization.h>
#include <unistd.h>

@interface GroveDelegate : NSObject <VZVirtualMachineDelegate>
@end
@implementation GroveDelegate
- (void)guestDidStopVirtualMachine:(VZVirtualMachine *)vm { exit(0); }
- (void)virtualMachine:(VZVirtualMachine *)vm didStopWithError:(NSError *)error {
    fprintf(stderr, "VM stopped: %s\n", error.localizedDescription.UTF8String);
    exit(1);
}
@end

int grove_boot(int parent, int large) {
    @autoreleasepool {
        if (![VZVirtualMachine isSupported]) {
            fprintf(stderr,"Virtualization unavailable. Check Apple Silicon and the virtualization entitlement.\n");
            return 1;
        }
        VZVirtualMachineConfiguration *c = [VZVirtualMachineConfiguration new];
        VZLinuxBootLoader *linux = [[VZLinuxBootLoader alloc] initWithKernelURL:[NSURL fileURLWithPath:@"Image"]];
        linux.initialRamdiskURL = [NSURL fileURLWithPath:@"ramdisk"];
        linux.commandLine = @"console=hvc0 rdinit=/grove-init panic=-1 quiet";
        c.bootLoader = linux;
        c.CPUCount = large ? 6 : 2;
        c.memorySize = (large ? 14336ULL : 2048ULL) << 20;
        c.entropyDevices = @[[[VZVirtioEntropyDeviceConfiguration alloc] init]];
        VZVirtioConsoleDeviceSerialPortConfiguration *port = [[VZVirtioConsoleDeviceSerialPortConfiguration alloc] init];
        port.attachment = [[VZFileHandleSerialPortAttachment alloc] initWithFileHandleForReading:nil
            fileHandleForWriting:[NSFileHandle fileHandleWithStandardOutput]];
        c.serialPorts = @[port];
        NSError *error = nil;
        if (![c validateWithError:&error]) {
            fprintf(stderr, "Invalid VM: %s\n", error.localizedDescription.UTF8String);
            return 1;
        }
        static VZVirtualMachine *vm;
        static GroveDelegate *delegate;
        delegate = [GroveDelegate new];
        vm = [[VZVirtualMachine alloc] initWithConfiguration:c];
        vm.delegate = delegate;
        // If the supervisor is killed, release the guest even during startup.
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
            while (getppid() == parent) usleep(100000);
            _exit(2);
        });
        [vm startWithCompletionHandler:^(NSError *failure) {
            if (failure) {
                fprintf(stderr,"VM start: %s\n", failure.localizedDescription.UTF8String);
                exit(1);
            }
        }];
        dispatch_main();
    }
}
