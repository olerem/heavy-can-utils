# Network Emulation using systemd-networkd

## Purpose

Modern heavy-duty machines separate networks to prevent implement faults from
compromising powertrain control. These configurations emulate that physical
isolation by creating distinct virtual CAN interfaces.

## Deployment Instructions
1. Copy or symlink these configuration files to `/etc/systemd/network/`:
   ```bash
   sudo cp 80-vcan-pt.netdev 80-vcan-pt.network /etc/systemd/network/
   sudo cp 81-vcan-iso.netdev 81-vcan-iso.network /etc/systemd/network/
   sudo cp 82-vcan-cab.netdev 82-vcan-cab.network /etc/systemd/network/
   ```
2. Restart `systemd-networkd` or reload configurations to apply the changes:
   ```bash
   sudo systemctl restart systemd-networkd
   # OR
   sudo networkctl reload
   ```
3. Verify the state of the interfaces:
   ```bash
   networkctl status vcan-pt vcan-iso vcan-cab
   ```

## Routing Note
Traffic does not flow between these interfaces natively. A userspace gateway
daemon (e.g., `hcan-tecud`) is required to bridge `vcan-pt` and `vcan-iso`.
