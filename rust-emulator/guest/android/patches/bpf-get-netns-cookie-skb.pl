#!/usr/bin/env perl
# Backport bpf_get_netns_cookie for sk_buff BPF programs (TC/sk_filter/cg_skb).
# Android 17's netbpfload selects ingress_stats_6_12_75_26q2 on Linux >= 6.12.75,
# which calls bpf_get_netns_cookie(ctx) from BPF_PROG_TYPE_SCHED_CLS.
use strict;
use warnings;

my $path = shift @ARGV or die "usage: $0 <net/core/filter.c>\n";
local $/;
open my $in, '<', $path or die "open $path: $!\n";
my $src = <$in>;
close $in;

if (index($src, 'bpf_get_netns_cookie_skb_proto') >= 0) {
    print "bpf_get_netns_cookie_skb already applied\n";
    exit 0;
}

my $anchor_fn = <<'EOF';
static const struct bpf_func_proto bpf_get_netns_cookie_sk_msg_proto = {
	.func		= bpf_get_netns_cookie_sk_msg,
	.gpl_only	= false,
	.ret_type	= RET_INTEGER,
	.arg1_type	= ARG_PTR_TO_CTX_OR_NULL,
};
EOF

my $addition_fn = $anchor_fn . <<'EOF';

BPF_CALL_1(bpf_get_netns_cookie_skb, struct sk_buff *, ctx)
{
	const struct net *net = &init_net;

	if (ctx) {
		if (ctx->sk)
			net = sock_net(ctx->sk);
		else if (ctx->dev)
			net = dev_net(ctx->dev);
	}
	return net->net_cookie;
}

static const struct bpf_func_proto bpf_get_netns_cookie_skb_proto = {
	.func		= bpf_get_netns_cookie_skb,
	.gpl_only	= false,
	.ret_type	= RET_INTEGER,
	.arg1_type	= ARG_PTR_TO_CTX_OR_NULL,
};
EOF

my $c1 = ($src =~ s/\Q$anchor_fn\E/$addition_fn/g);
die "expected 1 bpf_get_netns_cookie_sk_msg_proto anchor, found $c1\n" if $c1 != 1;

my $anchor_sk = <<'EOF';
	case BPF_FUNC_get_socket_cookie:
		return &bpf_get_socket_cookie_proto;
	case BPF_FUNC_get_socket_uid:
		return &bpf_get_socket_uid_proto;
EOF

my $replacement_sk = <<'EOF';
	case BPF_FUNC_get_socket_cookie:
		return &bpf_get_socket_cookie_proto;
	case BPF_FUNC_get_netns_cookie:
		return &bpf_get_netns_cookie_skb_proto;
	case BPF_FUNC_get_socket_uid:
		return &bpf_get_socket_uid_proto;
EOF

my $c2 = ($src =~ s/\Q$anchor_sk\E/$replacement_sk/g);
die "expected 3 get_socket_cookie/uid anchors (sk_filter + tc_cls_act + sk_skb), found $c2\n" if $c2 != 3;

open my $out, '>', $path or die "write $path: $!\n";
print $out $src;
close $out;
print "patched $path (fn=$c1, switch=$c2)\n";
