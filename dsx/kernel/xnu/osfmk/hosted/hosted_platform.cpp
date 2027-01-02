/* SPDX-License-Identifier: Apache-2.0 */
/*
 * The platform of a kernel that is a host program, in the place of the extension that knows a
 * machine. There is no bus to look at. What the kernel asks a platform for is the time of day, and
 * to end.
 */
#include <IOKit/IOLib.h>
#include <IOKit/IOPlatformExpert.h>

#include "hosted.h"

class HostedPlatform : public IOPlatformExpert
{
	OSDeclareDefaultStructors(HostedPlatform);

public:
	bool start(IOService *provider) APPLE_KEXT_OVERRIDE;
	long getGMTTimeOfDay(void) APPLE_KEXT_OVERRIDE;
	void getUTCTimeOfDay(clock_sec_t *secs, clock_nsec_t *nsecs) APPLE_KEXT_OVERRIDE;
	int haltRestart(unsigned int type) APPLE_KEXT_OVERRIDE;
	bool getMachineName(char *name, int maxLength) APPLE_KEXT_OVERRIDE;
};

#define super IOPlatformExpert
OSDefineMetaClassAndStructors(HostedPlatform, IOPlatformExpert);

bool
HostedPlatform::start(IOService *provider)
{
	if (!super::start(provider)) {
		return false;
	}
	/*
	 * The kernel does not set its calendar before there is a clock, nor go on before the settings
	 * kept by the machine can be asked for. The clock is the host's. There are no such settings, and
	 * whoever asks for one is told so.
	 */
	publishResource("IORTC");
	registerNVRAMController(NULL);
	return true;
}

/*
 * A guest that sets its clock sets its own calendar. The host's clock is not the guest's to set, so
 * setUTCTimeOfDay() stays the one that does nothing.
 */
void
HostedPlatform::getUTCTimeOfDay(clock_sec_t *secs, clock_nsec_t *nsecs)
{
	uint64_t now = hosted_wall_clock();

	*secs = (clock_sec_t)(now / NSEC_PER_SEC);
	*nsecs = (clock_nsec_t)(now % NSEC_PER_SEC);
}

long
HostedPlatform::getGMTTimeOfDay(void)
{
	return (long)(hosted_wall_clock() / NSEC_PER_SEC);
}

/*
 * hw.machine, which uname and whoever builds for this machine ask: the processor, as a Mac says it. Which
 * model it is stays unknown, as it is none of Apple's.
 */
bool
HostedPlatform::getMachineName(char *name, int maxLength)
{
	return maxLength > 0 && strlcpy(name, "x86_64", (size_t)maxLength) < (size_t)maxLength;
}

int
HostedPlatform::haltRestart(unsigned int type)
{
	switch (type) {
	case kPEHaltCPU:
	case kPEUPSDelayHaltCPU:
		hosted_power(HOSTED_EXIT_HALTED);
	case kPERestartCPU:
		hosted_power(HOSTED_EXIT_RESTARTED);
	case kPEPanicRestartCPU:
		hosted_power(HOSTED_EXIT_PANIC);
	default:
		return super::haltRestart(type);
	}
}
