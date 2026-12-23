use super::*;
use std::vec::Vec;

const MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
const XID: u32 = 0x1234_5678;
const SERVER: Ip = [10, 0, 5, 2];
const OFFERED: Ip = [10, 0, 5, 40];
const MASK: Ip = [255, 255, 255, 0];
const DNS: Ip = [10, 0, 5, 3];
const S: u64 = 1000;

/// A reply's options, as code and body.
type Opts = Vec<(u8, Vec<u8>)>;

/// A server's reply as bytes: message type `kind`, `yiaddr`, then `opts`.
fn reply_bytes(kind: u8, xid: u32, mac: &[u8; 6], yiaddr: Ip, opts: &[(u8, &[u8])]) -> Vec<u8> {
    let mut m = std::vec![0u8; 236];
    m[0] = 2;
    m[1] = 1;
    m[2] = 6;
    m[4..8].copy_from_slice(&xid.to_be_bytes());
    m[16..20].copy_from_slice(&yiaddr);
    m[28..34].copy_from_slice(mac);
    m.extend_from_slice(&[99, 130, 83, 99]);
    m.extend_from_slice(&[53, 1, kind]);
    for (code, body) in opts {
        m.push(*code);
        m.push(body.len() as u8);
        m.extend_from_slice(body);
    }
    m.push(255);
    m
}

/// The options a good server gives: its id, a mask, router, DNS, a lease.
fn good_opts(lease: u32) -> Vec<(u8, Vec<u8>)> {
    std::vec![
        (54, SERVER.to_vec()),
        (1, MASK.to_vec()),
        (3, SERVER.to_vec()),
        (6, DNS.to_vec()),
        (51, lease.to_be_bytes().to_vec()),
    ]
}

fn reply(kind: Kind, xid: u32, address: Ip, opts: &[(u8, Vec<u8>)]) -> Reply {
    let code = match kind {
        Kind::Offer => 2,
        Kind::Ack => 5,
        Kind::Nak => 6,
    };
    let o: Vec<(u8, &[u8])> = opts.iter().map(|(c, b)| (*c, b.as_slice())).collect();
    parse_reply(&reply_bytes(code, xid, &MAC, address, &o), xid, &MAC).expect("a reply the parser reads")
}

fn good_config() -> Config {
    Config { address: OFFERED, mask: MASK, gateway: Some(SERVER), dns: Some(DNS) }
}

/// A client bound at `at` to a lease of `lease` seconds.
fn bound(at: u64, lease: u32) -> Client {
    let mut c = Client::new(MAC, XID);
    assert_eq!(c.poll(at).send, Some(Send::Discover));
    let xid = c.xid();
    c.on_reply(at, &reply(Kind::Offer, xid, OFFERED, &good_opts(lease)));
    let step = c.on_reply(at, &reply(Kind::Ack, xid, OFFERED, &good_opts(lease)));
    assert!(matches!(step.event, Some(Event::Bound(_))), "{step:?}");
    c
}

fn opt(m: &[u8], code: u8) -> Option<Vec<u8>> {
    let mut at = 240;
    while at < m.len() && m[at] != 255 {
        if m[at] == 0 {
            at += 1;
            continue;
        }
        let len = m[at + 1] as usize;
        if m[at] == code {
            return Some(m[at + 2..at + 2 + len].to_vec());
        }
        at += 2 + len;
    }
    None
}

#[test]
fn a_discover_is_a_request_of_type_1_asking_the_parameters() {
    let mut m = [0u8; MESSAGE_LEN];
    build_discover(&mut m, XID, &MAC);
    assert_eq!(&m[..3], &[1, 1, 6]);
    assert_eq!(&m[4..8], &XID.to_be_bytes());
    assert_eq!(&m[12..16], &[0; 4], "no ciaddr");
    assert_eq!(&m[28..34], &MAC);
    assert_eq!(&m[236..240], &[99, 130, 83, 99]);
    assert_eq!(opt(&m, 53), Some(std::vec![1]));
    assert_eq!(opt(&m, 55), Some(std::vec![1, 3, 6, 51, 58, 59]));
    assert_eq!(opt(&m, 50), None);
    // A reply parser takes no request, its own least of all.
    assert_eq!(parse_reply(&m, XID, &MAC), None);
}

#[test]
fn a_request_carries_what_its_state_asks() {
    let mut m = [0u8; MESSAGE_LEN];
    build_request(&mut m, XID, &MAC, &Request { requested: Some(OFFERED), server_id: Some(SERVER), ciaddr: None, to: To::Broadcast });
    assert_eq!(opt(&m, 53), Some(std::vec![3]));
    assert_eq!(opt(&m, 50), Some(OFFERED.to_vec()));
    assert_eq!(opt(&m, 54), Some(SERVER.to_vec()));
    assert_eq!(&m[12..16], &[0; 4]);
    build_request(&mut m, XID, &MAC, &Request { requested: None, server_id: None, ciaddr: Some(OFFERED), to: To::Server(SERVER) });
    assert_eq!(&m[12..16], &OFFERED);
    assert_eq!((opt(&m, 50), opt(&m, 54)), (None, None));
    assert_eq!(opt(&m, 55), Some(std::vec![1, 3, 6, 51, 58, 59]));
}

#[test]
fn a_reply_is_read_with_its_options() {
    let r = reply(Kind::Offer, XID, OFFERED, &good_opts(86400));
    assert_eq!(r, Reply { kind: Kind::Offer, address: OFFERED, server: Some(SERVER), mask: Some(MASK), router: Some(SERVER), dns: Some(DNS), lease: Some(86400), t1: None, t2: None });
    // Pads, an option not read, two routers and two DNS servers: the first
    // of each, the rest skipped by length.
    let m = reply_bytes(5, XID, &MAC, OFFERED, &[(0, &[]), (12, b"host"), (3, &[10, 0, 5, 2, 10, 0, 5, 9]), (6, &[10, 0, 5, 3, 8, 8, 8, 8]), (6, &[1, 1, 1, 1])]);
    let r = parse_reply(&m, XID, &MAC).unwrap();
    assert_eq!((r.kind, r.router, r.dns), (Kind::Ack, Some(SERVER), Some(DNS)));
}

#[test]
fn a_reply_not_for_this_client_or_not_whole_is_refused() {
    let good = reply_bytes(2, XID, &MAC, OFFERED, &[(54, &SERVER)]);
    assert!(parse_reply(&good, XID, &MAC).is_some());
    assert_eq!(parse_reply(&good, XID + 1, &MAC), None, "another exchange");
    assert_eq!(parse_reply(&good, XID, &[0x52, 0x54, 0, 0, 0, 1]), None, "another machine");
    let mut m = good.clone();
    m[0] = 1;
    assert_eq!(parse_reply(&m, XID, &MAC), None, "a request");
    let mut m = good.clone();
    m[236] = 0;
    assert_eq!(parse_reply(&m, XID, &MAC), None, "no cookie");
    assert_eq!(parse_reply(&good[..239], XID, &MAC), None, "short of the cookie");
    // An option running past the end.
    let mut m = good.clone();
    m.pop();
    m.extend_from_slice(&[54, 4, 10, 0]);
    assert_eq!(parse_reply(&m, XID, &MAC), None, "an option cut short");
    // No message type, or one a server does not send.
    let mut m = reply_bytes(2, XID, &MAC, OFFERED, &[]);
    m[242] = 3;
    assert_eq!(parse_reply(&m, XID, &MAC), None, "a REQUEST's type");
    let mut m = good;
    // The type option's three bytes made pads.
    m[240] = 0;
    m[241] = 0;
    m[242] = 0;
    assert_eq!(parse_reply(&m, XID, &MAC), None, "no type");
}

/// D2: at once, then 4, 8, 16, 32 and 64 s apart, then every 64 s.
#[test]
fn discover_backs_off_and_holds_at_64_seconds() {
    let mut c = Client::new(MAC, XID);
    let mut sent = Vec::new();
    for t in 0..=320 {
        if c.poll(t * S).send == Some(Send::Discover) {
            sent.push(t);
        }
    }
    assert_eq!(sent, std::vec![0, 4, 12, 28, 60, 124, 188, 252, 316]);
    assert_eq!(c.state(), State::Selecting);
    assert_eq!(c.lease(), None);
}

#[test]
fn an_offer_is_asked_for_by_broadcast_and_an_ack_binds_it() {
    let mut c = Client::new(MAC, XID);
    c.poll(0);
    let step = c.on_reply(S, &reply(Kind::Offer, XID, OFFERED, &good_opts(86400)));
    assert_eq!(step.send, Some(Send::Request(Request { requested: Some(OFFERED), server_id: Some(SERVER), ciaddr: None, to: To::Broadcast })));
    assert_eq!(c.state(), State::Requesting);
    let step = c.on_reply(2 * S, &reply(Kind::Ack, XID, OFFERED, &good_opts(86400)));
    let lease = Lease { config: good_config(), server: SERVER, seconds: 86400 };
    assert_eq!(step, Step { send: None, event: Some(Event::Bound(lease)) });
    assert_eq!((c.state(), c.lease()), (State::Bound, Some(lease)));
    assert_eq!(c.due(), 2 * S + 43200 * S, "T1, half the lease");
}

#[test]
fn an_offer_with_no_server_id_is_not_taken() {
    let mut c = Client::new(MAC, XID);
    c.poll(0);
    let step = c.on_reply(S, &reply(Kind::Offer, XID, OFFERED, &[(1, MASK.to_vec())]));
    assert_eq!((step, c.state()), (Step::default(), State::Selecting));
}

#[test]
fn an_unanswered_request_is_sent_three_more_times_then_discover() {
    let mut c = Client::new(MAC, XID);
    c.poll(0);
    c.on_reply(0, &reply(Kind::Offer, XID, OFFERED, &good_opts(86400)));
    let mut sent = Vec::new();
    for t in 1..=100 {
        match c.poll(t * S).send {
            Some(Send::Request(_)) => sent.push((t, 'R')),
            Some(Send::Discover) => sent.push((t, 'D')),
            None => {}
        }
    }
    assert_eq!(&sent[..4], &[(4, 'R'), (12, 'R'), (28, 'R'), (60, 'D')]);
    assert_ne!(c.xid(), XID, "the new exchange has its own id");
}

#[test]
fn an_ack_for_another_address_or_from_another_server_is_not_taken() {
    let mut c = Client::new(MAC, XID);
    c.poll(0);
    c.on_reply(0, &reply(Kind::Offer, XID, OFFERED, &good_opts(86400)));
    assert_eq!(c.on_reply(0, &reply(Kind::Ack, XID, [10, 0, 5, 41], &good_opts(86400))), Step::default());
    let mut other = good_opts(86400);
    other[0].1 = std::vec![10, 0, 5, 9];
    assert_eq!(c.on_reply(0, &reply(Kind::Ack, XID, OFFERED, &other)), Step::default());
    assert_eq!(c.state(), State::Requesting);
}

/// An ACK is used only if a file could say the same; one with no mask or
/// no lease time is refused too, and the client waits 10 s.
#[test]
fn an_ack_no_file_could_give_is_refused_and_the_client_starts_again() {
    let cases: [(Opts, Refusal); 4] = [
        (good_opts(86400).into_iter().filter(|(c, _)| *c != 1).collect(), Refusal::NoMask),
        (good_opts(86400).into_iter().filter(|(c, _)| *c != 51).collect(), Refusal::NoLeaseTime),
        (good_opts(86400).into_iter().map(|(c, b)| if c == 3 { (3, std::vec![10, 0, 6, 1]) } else { (c, b) }).collect(), Refusal::Values(netconf::Error::BadGateway)),
        (good_opts(86400).into_iter().map(|(c, b)| if c == 1 { (1, std::vec![255, 0, 255, 0]) } else { (c, b) }).collect(), Refusal::Values(netconf::Error::BadMask)),
    ];
    for (opts, why) in cases {
        let mut c = Client::new(MAC, XID);
        c.poll(0);
        c.on_reply(0, &reply(Kind::Offer, XID, OFFERED, &good_opts(86400)));
        let step = c.on_reply(S, &reply(Kind::Ack, XID, OFFERED, &opts));
        assert_eq!(step, Step { send: None, event: Some(Event::Refused(why)) });
        assert_eq!((c.state(), c.lease()), (State::Init, None));
        assert_eq!(c.poll(10 * S).send, None, "{why:?}: not before 10 s");
        assert_eq!(c.poll(11 * S).send, Some(Send::Discover), "{why:?}");
    }
}

#[test]
fn a_nak_of_an_offer_waits_4_seconds_then_discover() {
    let mut c = Client::new(MAC, XID);
    c.poll(0);
    c.on_reply(0, &reply(Kind::Offer, XID, OFFERED, &good_opts(86400)));
    assert_eq!(c.on_reply(S, &reply(Kind::Nak, XID, [0; 4], &[(54, SERVER.to_vec())])), Step::default());
    assert_eq!(c.state(), State::Init);
    assert_eq!(c.poll(4 * S).send, None);
    assert_eq!(c.poll(5 * S).send, Some(Send::Discover));
}

/// D3: a REQUEST to the server at T1, again after half the time to T2 (at
/// least 60 s), a broadcast at T2, and at the end the lease lost.
#[test]
fn a_lease_is_renewed_at_t1_rebound_at_t2_and_lost_at_its_end() {
    let mut c = bound(0, 1000);
    let mut sent = Vec::new();
    let mut lost = None;
    for t in 0..=1000 {
        let step = c.poll(t * S);
        if let Some(Send::Request(r)) = step.send {
            assert_eq!((r.ciaddr, r.requested, r.server_id), (Some(OFFERED), None, None));
            sent.push((t, r.to));
        }
        if let Some(Event::Lost(why)) = step.event {
            lost = Some((t, why, step.send));
        }
    }
    let unicast = To::Server(SERVER);
    // T1 500 s, T2 875 s, the end 1000 s, polled each whole second: half of
    // 375 s to 687.5, of 187 s to 781.5, then 60 s (half is less) to 842,
    // then capped at T2; from T2 half of 125 s to 937.5, then 60 s to 998,
    // then capped at the end.
    assert_eq!(sent, std::vec![(500, unicast), (688, unicast), (782, unicast), (842, unicast), (875, To::Broadcast), (938, To::Broadcast), (998, To::Broadcast)]);
    assert_eq!(lost, Some((1000, Lost::Expired, Some(Send::Discover))));
    assert_eq!((c.lease(), c.state()), (None, State::Selecting));
}

#[test]
fn a_renewal_ack_renews_and_says_whether_anything_changed() {
    let mut c = bound(0, 1000);
    c.poll(500 * S);
    assert_eq!(c.state(), State::Renewing);
    let xid = c.xid();
    let step = c.on_reply(510 * S, &reply(Kind::Ack, xid, OFFERED, &good_opts(1000)));
    assert_eq!(step.event, Some(Event::Renewed { lease: Lease { config: good_config(), server: SERVER, seconds: 1000 }, changed: false }));
    assert_eq!((c.state(), c.due()), (State::Bound, 1010 * S), "T1 counted from the renewal");
    // At the next T1 the server gives another DNS server.
    c.poll(1010 * S);
    let xid = c.xid();
    let mut opts = good_opts(1000);
    opts[3].1 = std::vec![10, 0, 5, 4];
    let step = c.on_reply(1011 * S, &reply(Kind::Ack, xid, OFFERED, &opts));
    assert!(matches!(step.event, Some(Event::Renewed { changed: true, lease }) if lease.config.dns == Some([10, 0, 5, 4])), "{step:?}");
}

#[test]
fn a_renewal_ack_no_file_could_give_keeps_the_lease() {
    let mut c = bound(0, 1000);
    c.poll(500 * S);
    let xid = c.xid();
    let opts: Vec<(u8, Vec<u8>)> = good_opts(1000).into_iter().filter(|(c, _)| *c != 1).collect();
    let step = c.on_reply(510 * S, &reply(Kind::Ack, xid, OFFERED, &opts));
    assert_eq!(step.event, Some(Event::Refused(Refusal::NoMask)));
    assert_eq!((c.state(), c.lease().map(|l| l.config)), (State::Renewing, Some(good_config())));
}

#[test]
fn a_nak_while_renewing_loses_the_lease_at_once() {
    let mut c = bound(0, 1000);
    c.poll(875 * S);
    assert_eq!(c.state(), State::Rebinding);
    let xid = c.xid();
    let step = c.on_reply(876 * S, &reply(Kind::Nak, xid, [0; 4], &[]));
    assert_eq!(step, Step { send: Some(Send::Discover), event: Some(Event::Lost(Lost::Nak)) });
    assert_eq!(c.lease(), None);
    assert_ne!(c.xid(), xid);
}

#[test]
fn a_nak_while_renewing_is_taken_from_the_leases_server_alone() {
    let mut c = bound(0, 1000);
    c.poll(500 * S);
    assert_eq!(c.state(), State::Renewing);
    let xid = c.xid();
    for opts in [std::vec![(54, std::vec![10, 0, 5, 9])], std::vec![]] {
        assert_eq!(c.on_reply(501 * S, &reply(Kind::Nak, xid, [0; 4], &opts)), Step::default(), "{opts:?}");
        assert_eq!(c.lease().map(|l| l.config), Some(good_config()));
    }
    let step = c.on_reply(502 * S, &reply(Kind::Nak, xid, [0; 4], &[(54, SERVER.to_vec())]));
    assert_eq!(step.event, Some(Event::Lost(Lost::Nak)));
}

#[test]
fn each_renewal_exchange_has_an_id_of_its_own() {
    let mut c = bound(0, 1000);
    let at_bind = c.xid();
    c.poll(500 * S);
    let renewing = c.xid();
    assert_ne!(renewing, at_bind, "an id seen at boot does not name the renewal");
    c.poll(688 * S);
    assert_eq!(c.xid(), renewing, "a retry keeps its exchange's id");
    c.poll(875 * S);
    assert_eq!(c.state(), State::Rebinding);
    assert_ne!(c.xid(), renewing);
}

#[test]
fn a_lease_under_a_minute_is_refused() {
    for (lease, refused) in [(0, true), (MIN_LEASE_S - 1, true), (MIN_LEASE_S, false)] {
        let mut c = Client::new(MAC, XID);
        c.poll(0);
        let xid = c.xid();
        c.on_reply(0, &reply(Kind::Offer, xid, OFFERED, &good_opts(lease)));
        let step = c.on_reply(0, &reply(Kind::Ack, xid, OFFERED, &good_opts(lease)));
        if refused {
            assert_eq!(step.event, Some(Event::Refused(Refusal::TooShort)), "{lease}");
            // Asked again after the refusal's wait, not at once.
            assert_eq!((c.state(), c.due()), (State::Init, 10 * S), "{lease}");
            assert_eq!(c.poll(S), Step::default());
        } else {
            assert!(matches!(step.event, Some(Event::Bound(_))), "{lease}");
        }
    }
}

#[test]
fn t1_and_t2_options_are_used_only_in_order() {
    let lease_with = |t1: u32, t2: u32| {
        let mut opts = good_opts(1000);
        opts.push((58, t1.to_be_bytes().to_vec()));
        opts.push((59, t2.to_be_bytes().to_vec()));
        let mut c = Client::new(MAC, XID);
        c.poll(0);
        c.on_reply(0, &reply(Kind::Offer, XID, OFFERED, &opts));
        c.on_reply(0, &reply(Kind::Ack, XID, OFFERED, &opts));
        c.due()
    };
    assert_eq!(lease_with(100, 200), 100 * S);
    assert_eq!(lease_with(300, 200), 500 * S, "T1 after T2: the defaults");
    assert_eq!(lease_with(100, 1000), 500 * S, "T2 at the lease's end: the defaults");
}

#[test]
fn an_infinite_lease_is_never_renewed() {
    let mut c = bound(0, INFINITE);
    assert_eq!(c.due(), u64::MAX);
    assert_eq!(c.poll(u64::MAX - 1), Step::default());
    assert_eq!(c.state(), State::Bound);
}

#[test]
fn a_reply_out_of_its_state_is_ignored() {
    let mut c = Client::new(MAC, XID);
    c.poll(0);
    assert_eq!(c.on_reply(0, &reply(Kind::Ack, XID, OFFERED, &good_opts(1000))), Step::default());
    let mut c = bound(0, 1000);
    let xid = c.xid();
    for kind in [Kind::Offer, Kind::Ack, Kind::Nak] {
        assert_eq!(c.on_reply(S, &reply(kind, xid, OFFERED, &good_opts(1000))), Step::default(), "{kind:?} while bound");
    }
    assert_eq!(c.state(), State::Bound);
}
