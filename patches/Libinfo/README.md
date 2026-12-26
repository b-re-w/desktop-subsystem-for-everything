# Libinfo

Applies to Libinfo 600, commit `39b70c515baee5b609e7e91693edbd934b6845a1` of
<https://github.com/apple-oss-distributions/Libinfo>. The patch is under the Apple Public Source
License 2.0.

## 0001-do-without-mdnsresponder-and-notifyd.patch

DSG's lowest layer has neither mDNSResponder, which answers questions about host names on macOS, nor
notifyd, which tells a process that `/etc/hosts` changed. With this patch Libinfo does not ask the
first, and looks at the file's time instead of waiting for the second, as it already does for every
other file it reads. The patch goes when DSG has the two services.

Text for upstream. It is a proposal for a build without these services, so upstream would want it as
a setting:

> **Allow a build without mDNSResponder and notifyd**
>
> On a system without mDNSResponder and notifyd, a lookup first waits for a service that is not
> there, and a change of `/etc/hosts`, `/etc/services` or `/etc/protocols` is never seen, because
> their validation relies on notifications alone. This takes the module "mdns" out of the search
> order and lets the file module check these three files with `stat(2)`, as it does for the others.
