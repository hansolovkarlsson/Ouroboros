# DHCP, an address from the network: the plan

*Asked by Hans on 2026-12-22 ("go with fixed addresses for DHCP, plan
N1"), as item N1 of "Networking, after the Pi net arc" in `ROADMAP.md`.
This is the plan for that item. It opens with the one decision already
taken, then the decisions Hans has to make, each with a recommendation.
The steps after them assume the recommendations.*

**Status: planned 2026-12-22. Option (a) settled by Hans the same day.
Step 0, the reading, was done the same day (below). Hans settled D1 to
D5 as recommended and D6 as the home router, the same day ("All as
recommended", "Home router"). Steps 1 to 4 built the same day, on
branch `dhcp/plan`: the rig first (`make test-net-dhcp`, 13 of its 18
checks failing on the netd before it), the `dhcp` crate, `address dhcp`
in netconf, and the client in netd, after which all 18 pass.**

## Settled: cluster nodes keep fixed addresses

*Settled by Hans on 2026-12-22, option (a) of the two N1 offered.* The
cluster finds a peer's key by the peer's address
(`clusterkeys::find_by_ip`, the second field of
`/etc/cluster/authorized`), and a signed request carries the sender's own
address (`frame_signed_ed25519` reads `our_ip()`). So a node whose
address can change cannot be a cluster peer as the file stands. Under
(a) it doesn't need to: a node that is a cluster peer keeps a static
`/etc/net`, or a reservation in the router, and the manual says so.
`clusterkeys` and the wire are unchanged. Option (b), a peer's key found
by name (after N2) or by the key the export offers, stays open as a later
item: nothing here makes it harder.

## Decisions for Hans

**D1. The line: `address dhcp`, alone.** *Settled 2026-12-22, as recommended.* `/etc/net` with
the one line `address dhcp` asks for a lease, and the mask, gateway and
DNS server come from it (options 1, 3 and 6). Any other line beside it
refuses the file whole, as `netconf` refuses a file today, with the line
named. A `dns` line that overrides the lease's server can come later, if
it is wanted. The alternative, allowing the static keys beside `dhcp` as
overrides now, is more rules to write, test and explain for no case
anyone has asked for.

**D2. Before a lease: no address at all.** *Settled 2026-12-22, as recommended.* Until a lease
is bound, `our_ip()` has nothing to return. netd answers no ARP and no
echo, accepts no connection, opens no export, and a `ping`, `fetch`,
`dial` or `mount -r` is refused at once with "no address yet" rather than
sent from 0.0.0.0. DISCOVER is sent at once, then again after 4, 8, 16,
32 and 64 s, then every 64 s, for as long as there is no answer: RFC
2131's backoff, held at its last step rather than stopping. **QEMU's
defaults are never the fallback**: an address nobody gave the machine is
worse than none, since another machine may hold it.

**D3. A lease kept and a lease lost.** *Settled 2026-12-22, as recommended.* At T1 (option 58,
or half the lease) a REQUEST goes to the server that gave the lease; at
T2 (option 59, or seven eighths) one is broadcast to any server. At the
lease's end with no ACK the address goes: every connection is reset (a
RST to its peer, `Reset` on a `/net/tcp` status), and DISCOVER starts
again as at boot. A NAK at any point does the same at once. Each change
is one console line: the lease got, renewed (only when its values
change), lost and why.

**D4. A DHCP node that has a cluster identity: warn, don't refuse.**
*Settled 2026-12-22, as recommended.* With `address dhcp` and an `/etc/cluster/id`, netd says at
boot that its peers know it by an address a new lease can change, and
names the fix (a static `/etc/net`, or a reservation). It still opens the
export: a reservation makes a DHCP node a fine peer, and netd cannot see
a reservation. Refusing would turn away the one configuration (a) itself
recommends to a home network.

**D5. Following the cable: a step of its own, after the client works.**
*Settled 2026-12-22, as recommended.* The reading (R6) found that the Pi's kernel already sees a
link drop and return, once a second, and netd is never told; and that
virtio-net does not negotiate the link-status feature at all, so on QEMU
nothing sees a link change. A link answer for netd is new ABI in both
drivers. It is worth having (a board moved to another network asks for a
lease there, without waiting out a lease that may last a day), but it is
not needed for a board that stays plugged in, so it comes after the
client and its rig are in, as step 5.

**D6. The board's DHCP server.** *Settled 2026-12-22: the home router.* The
boards' switch has no DHCP server: the Mac is `192.168.77.1` on `en9` by
hand. Two ways to give board A one:
- **the home router**: the case N1 is for, with the board on the home
  network and the Mac reaching it there;
- **macOS's `bootpd` on `en9`**: the switch kept, the server on the Mac,
  set up by hand and taken down after.

## The reading (step 0, 2026-12-22)

**R1. netd's serve loop has no UDP arm.** `on_frame` takes ARP and ICMP
echo requests (`answer_unasked`), then TCP; anything else is dropped. UDP
is read only inside `resolve_ip`, a synchronous op that sends one query
and polls `recv` for 800 ms (`dns_payload` filters by the DNS server's
address and port 53). A DHCP exchange can't be one such op: DISCOVER
retries run for minutes and a lease's timers for hours. So the client
lives in the serve loop: a reply arm in `on_frame` (UDP, port 67 to 68,
our transaction id, our MAC in `chaddr`) and a timer pass beside the
connection timers.

**R2. The serve loop wakes often enough already.** `NET_WAIT` blocks
without a timeout when no connection has anything in flight, but the
supervisor's health ping wakes netd every `PING_INTERVAL` (64 ticks,
about 1.3 s) and the Pi's link check every second. DHCP's shortest timer
is 4 s, so its timers need no wake of their own; they are checked once a
pass, by `now()`, against deadlines in ticks (`syscall_abi::TICK_MS`).

**R3. netd's own address is read in ten places through `our_ip()`, and
in three more through `netconf_now()`.** Through `our_ip()`: ARP requests
and replies, ICMP echo, the TCP frame builder, the DNS frame, the signed
cluster frames (`frame_signed_ed25519`), a `cpu` run (`park_run`), and
`/net`'s files. Through `netconf_now()` directly: `answer_echo`, which
checks an echo request is for our address; `next_hop`, the route; and
`dns_server`. The unspellable way to make D2 hold: `our_ip()` and
`netconf_now()` return `Option`, and each caller says what it does with
none, so no path can send from 0.0.0.0 by forgetting to ask. The DHCP
client's own frames are the only ones built with source 0.0.0.0, and they
read neither.

**R4. The configuration is four atomics and a flag.** `set_netconf`
stores them, `netconf_now` reads them, and with the flag unset it answers
QEMU's defaults (`default_netconf`). Their comment says they change "at
most once after the start", at a reload after `mount -a`. A lease changes
them at any renewal, and its loss clears them. The flag gains a third
state (DHCP, not bound), and the comment changes with it.

**R5. `reload_after_mount` re-runs `load_auth` whole, `/etc/net` last**,
when a load found nothing mounted. An `address dhcp` read there starts
the client the same way as one read at boot. A file that changes from
static to DHCP under a running netd is not a case today (nothing re-reads
a file that was read), and stays out.

**R6. Link changes.** On the Pi, `genetnic.rs`'s `link_at_wait` asks the
PHY once a second from `NET_WAIT` and logs a drop and a return
(`genet: link down`, `link up ... 1000 Mb/s`), but nothing reaches netd.
`virtio_net.rs` negotiates only `VIRTIO_NET_F_MAC` and
`VIRTIO_F_VERSION_1`, not `VIRTIO_NET_F_STATUS`, so QEMU's
`set_link net0 off` is invisible to the guest. D5's step needs both.

**R7. QEMU's user network has a DHCP server**, at the host address of
its network: with `-netdev user,net=10.0.5.0/24,dhcpstart=10.0.5.40` it
offers `10.0.5.40` with gateway `10.0.5.2` and DNS `10.0.5.3`, none of
which netd's defaults (`10.0.2.15`, `.2`, `.3`) can be mistaken for. Its
lease is libslirp's fixed 24 h (by its source; the rig's pcap shows
option 51 and settles it), so a boot cannot reach T1. Renewal and expiry
are checked in the crate's host tests only, and the rig says so.

## Steps

**1. The rig first: `test-net-dhcp`.** A QEMU boot on a copy of the ext2
image, `/etc/net` holding `address dhcp`, the network as R7 sets it, with
a pcap and a hostfwd to port 80. Checks:
- netd's boot line names `10.0.5.40/24`, gateway `10.0.5.2`, DNS
  `10.0.5.3`, from DHCP;
- `ping 10.0.5.2` answers, and the host fetches a page through the
  hostfwd;
- `tcpdump -v -r` on the pcap decodes DISCOVER, OFFER, REQUEST and ACK in
  that order, our MAC in each: the foreign observer;
- a boot with a static `/etc/net` is as before, and one with `address
  dhcp` beside another line is refused whole, the line named.

It must fail on today's netd (the file refused, `dhcp` not an address)
before any code is written.

**2. A pure crate, `dhcp`, beside `netconf`.** No heap, no I/O.
- Builds DISCOVER and REQUEST (`chaddr` our MAC, a transaction id from
  the caller, option 55 asking for 1, 3, 6, 51, 58, 59; REQUEST carrying
  50 and 54), and parses OFFER, ACK and NAK, refusing a reply whose
  `xid`, `chaddr`, cookie or lengths are wrong.
- The client's states (INIT, SELECTING, REQUESTING, BOUND, RENEWING,
  REBINDING) with `now` passed in, each answering what to send and when
  to be asked again.
- Host tests walk each state with each event, and one mutation per rule
  must turn a named test red. Its vectors include the exchange the rig's
  pcap captured from QEMU, so the parser is checked on bytes it did not
  write.

**3. `netconf`: `address dhcp`.** `parse` answers a static configuration
or a DHCP one (D1), with host tests for each refusal.

**4. netd: the client wired in.**
- `our_ip()` and `netconf_now()` return `Option` (R3), and each of
  their callers says what it does with none (D2).
- The reply arm in `on_frame` and the timer pass (R1, R2); DISCOVER and
  REQUEST sent from 0.0.0.0 to the broadcast address.
- The configuration's third state (R4), set by a lease, cleared by its
  loss (D3), and started again by a reload (R5).
- D4's warning.

*Built 2026-12-22, with one departure from D2's text.* `ping`,
`resolve` and `fetch` say "no address yet", each from a new result code
(`NET_PING_NO_ADDRESS`, `NET_RESOLVE_NO_ADDRESS`, `NET_FETCH_NO_ADDRESS`)
that sits beside the ones already there. A `/net/tcp` connect with no
address is refused as one with no route is, so `dial` still says
"connect refused". Its own word would need a new file-error value, and
those sit below `FS_ERR_MIN`, a floor shared with C's `sys.h` and with
the export's wire, so moving it is an ABI step of its own and not one
this item should take on the side. A renewal whose answer names a new
address resets the connections as a lost lease does, before the new
address is set: D3 does not name the case, and a connection left on an
address the machine no longer has would wait out its peer's timers.

The three controls, run 2026-12-22, each failed only its own checks: the
client never sending failed seven (the lease line, HTTP, the ping and the
four wire checks), option 3 ignored failed the lease line alone (the
ping's target is on the subnet, so no route is needed), and the lease
never stored failed HTTP and the ping. No rig reaches a renewal, a NAK, a
lease's end or a renewal naming a new address: the crate's host tests
walk the states, and netd's half of those events is read, not run.

The review of step 4 (`/code-review high`, the same day) found four
things, all fixed: a reload while the client ran unbound a held lease
for good (the client was kept bound, and a renewal that changed nothing
never set the address again), so a running client is now kept across a
reload, and a reload that changes the address resets the connections
made at the old one; a lease of 0 seconds was bound and lost in one pass,
over and over, so a lease under a minute is refused; with no address a
SYN still took a slot, so netd takes no TCP segment then; and any
server's NAK ended a renewal under an id the whole lease shared, so a
renewal takes only its server's NAK and each exchange has its own id.
The crate's three each have a test that a mutation turned red; netd's
two are not reached by any rig (a reload needs the root mounted late
with a lease held, and the SYN a peer that still has the old address).

Then the rig passes, with three controls that each break only the check
meant for them: the client never sends; option 3 ignored (the gateway
check fails); the lease's values never stored (the boot line). Then the
guard rigs below.

**5. Following the cable (D5).** `VIRTIO_NET_F_STATUS` negotiated and the
link read on QEMU; on the Pi, the link changes `genetnic.rs` already sees
handed to netd; one new answer for netd to read the link by. On a link's
return netd asks again for the lease it holds (a REQUEST, RFC 2131's
INIT-REBOOT). The rig gains a case driven by QEMU's monitor `set_link
net0 off` and `on`.

**6. The board.** Board A on D6's network takes a lease, and the Mac
reaches it by `ssh` at the leased address; a cable pulled and put back
asks again (after step 5). A cluster peer stays on its static `/etc/net`.

**7. The records.** The manual (`/etc/net`'s `address dhcp`, and
the rule for cluster nodes), `CHANGELOG.md`, `testing-pi4.md`'s run,
`gap-analysis.md`'s network row, `ROADMAP.md`'s N1, and
`docs/testing/make-targets.md`'s entry for the rig.

## The rigs that must pass unchanged

`make test`, `test-net-config`, `test-net-dial`, `test-echo-reply`,
`test-net-flood`, `test-dial-download`, `test-dial-persist`,
`test-async-rmount`, `test-ssh`, `test-ssh-capacity` and
`test-sshd-restart`. Step 4 touches every path that reads the address,
so it runs all of them; steps 2 and 3 run `make test`.

## What it leaves for later

- **Option (b)**, a cluster peer found by something other than its
  address.
- **A `dns` line beside `address dhcp`** (D1).
- **A hostname sent with the lease (option 12)**, which belongs with N2's
  names.
