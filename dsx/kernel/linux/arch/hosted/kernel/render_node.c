// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
/*
 * A render node (/dev/dri/renderD128) where a program of the host draws for the guest.
 *
 * Programs that draw look for one before they look for a driver: Mesa's EGL takes a GPU for there
 * only when the compositor names its node. The drawing itself goes over a connection to the host
 * (/dev/host-graphics), so the node has a name and a number and nothing else: no memory can be
 * made with it. A host without such a program gives the guest no node.
 */

#include <linux/err.h>
#include <linux/init.h>
#include <linux/module.h>
#include <linux/platform_device.h>
#include <linux/string.h>

#include <drm/drm_drv.h>
#include <drm/drm_file.h>
#include <drm/drm_ioctl.h>

#include <asm/host.h>

/* What the guest calls the host's program that draws. */
#define DRAWS "graphics"

static const struct file_operations node_fops = {
	.owner		= THIS_MODULE,
	.open		= drm_open,
	.release	= drm_release,
	.unlocked_ioctl	= drm_ioctl,
	.compat_ioctl	= drm_compat_ioctl,
	.poll		= drm_poll,
	.read		= drm_read,
	.llseek		= noop_llseek,
	.fop_flags	= FOP_UNSIGNED_OFFSET,
};

/*
 * The kernel answers what any node is asked about buffers by the table of each open, which only a
 * driver with DRIVER_GEM has. That table stays empty.
 */
static const struct drm_driver node_driver = {
	.driver_features	= DRIVER_GEM | DRIVER_RENDER,
	.fops			= &node_fops,
	.name			= "host_graphics",
	.desc			= "Graphics of the host",
	.major			= 1,
};

static bool __init host_draws(void)
{
	char name[64];
	unsigned long index, length;

	for (index = 0; (length = hosted_host->link_name(index, name, sizeof(name))); index++) {
		if (length == strlen(DRAWS) && !memcmp(name, DRAWS, length))
			return true;
	}
	return false;
}

static int __init node_init(void)
{
	struct platform_device *device;
	struct drm_device *node;
	int error;

	if (!host_draws())
		return 0;
	/* Libraries that list the GPUs know a device by the bus it is on. */
	device = platform_device_register_simple("host_graphics", PLATFORM_DEVID_NONE, NULL, 0);
	if (IS_ERR(device))
		return PTR_ERR(device);
	node = drm_dev_alloc(&node_driver, &device->dev);
	if (IS_ERR(node)) {
		error = PTR_ERR(node);
		goto no_node;
	}
	error = drm_dev_register(node, 0);
	if (!error)
		return 0;
	drm_dev_put(node);
no_node:
	platform_device_unregister(device);
	return error;
}
late_initcall(node_init);
