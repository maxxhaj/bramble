# Network: getting a direct QUIC path to the VM

brambled listens for QUIC on a **fixed UDP port, 60010** (override with `BRAMBLE_QUIC_PORT`).
That port is inside 60001-60010, a range the VM's own iptables already accepts (it was opened
for mosh; mosh takes the lowest free port, so there's no clash). At start the log says:

    quic: listening on udp/60010, sockets [0.0.0.0:60010, [::]:60010]
    quic: direct addrs [10.0.0.73:60010, 100.80.165.85:60010, 129.159.18.71:60010]

If no direct path works, iroh falls back to the n0 relay in Frankfurt (~300 ms from
Hyderabad). The Mac then uses ssh instead, and the phone feels slow.

## Fix 1 (zero config): Tailscale
The VM is on the tailnet (100.80.165.85) and `tailscale0` is accepted by iptables. Install
Tailscale on the Mac and on the phone and log in with the same account. iroh finds the 100.x
address on its own and the path goes direct.

## Fix 2: open the port in Oracle Cloud
Oracle has a second firewall above the VM: the VCN security list. Open the port once in the console:

1. Oracle Cloud console → Networking → Virtual cloud networks → the VM's VCN
2. Subnet → its Security List → **Add Ingress Rules**
3. Source CIDR `0.0.0.0/0`, IP protocol **UDP**, destination port range **60010**
   (or `60001-60010` to cover mosh too) → Add

Check from the Mac: the Mac log should stop printing "quic only reaches the VM through a relay".

## Own relay (tcp/8443, v27)
When UDP is blocked, iroh falls back to a relay. n0's nearest is Frankfurt (~300 ms each way from India). brambled can serve its own iroh relay instead:
- `BRAMBLE_RELAY_URL=http://129-159-18-71.sslip.io:8443` (systemd drop-in `~/.config/systemd/user/brambled.service.d/relay.conf`), `BRAMBLE_RELAY_BIND` default `0.0.0.0:8443`. Plain http is fine: what crosses it is end-to-end QUIC.
- Only paired devices (and anyone while a pair link is live) may use it; others get `relay: denied <id>`.
- Oracle does not hairpin the public IP, so the VM's /etc/hosts maps the sslip name to 10.0.0.73 (herd-vm infra/phase1/92-bramble-relay.sh).
- Needs: iptables tcp/8443 (done) + Oracle VCN ingress TCP 8443 (console). Turn the env var on only after the VCN rule exists, or UDP-blocked clients lose their relay.
- The server sends the relay URL in `Addrs`; clients put it first in their relay map.
