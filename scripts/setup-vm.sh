#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"

mkdir -p ci
cat > ci/user-data <<'EOF'
#cloud-config
hostname: proxytui-test1
manage_etc_hosts: true
users:
  - name: tester
    sudo: ALL=(ALL) NOPASSWD:ALL
    shell: /bin/bash
    groups: sudo
    ssh_authorized_keys:
      - ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILg2j6b0CZ3k38Rq1L9LJEdMHdj+8YATG3S1bv6iuaEK github
ssh_pwauth: false
package_update: true
packages:
  - curl
  - git
  - build-essential
  - pkg-config
  - libssl-dev
  - tmux
  - jq
  - nftables
  - wireguard-tools
  - iproute2
  - unzip
  - ca-certificates
runcmd:
  - systemctl enable --now ssh
  - echo "proxytui-test1 ready" > /etc/motd
EOF
cat > ci/meta-data <<'EOF'
instance-id: proxytui-test1
local-hostname: proxytui-test1
EOF

if ! command -v xorriso >/dev/null; then
  echo "xorriso missing"; exit 1
fi
xorriso -as mkisofs -output proxytui-test1-cidata.iso -volid cidata -joliet -rock ci/user-data ci/meta-data >/dev/null 2>&1

if virsh -c qemu:///system list --all 2>/dev/null | grep -q proxytui-test1; then
  echo "VM proxytui-test1 already exists"; exit 0
fi

sudo mv -f ubuntu-26.04.img /var/lib/libvirt/images/proxytui-test1-base.img
sudo mv -f proxytui-test1-cidata.iso /var/lib/libvirt/images/
sudo qemu-img create -f qcow2 -F qcow2 -b /var/lib/libvirt/images/proxytui-test1-base.img /var/lib/libvirt/images/proxytui-test1.qcow2 40G

sudo virt-install \
  --name proxytui-test1 \
  --memory 4096 \
  --vcpus 4 \
  --disk path=/var/lib/libvirt/images/proxytui-test1.qcow2,format=qcow2,bus=virtio \
  --disk path=/var/lib/libvirt/images/proxytui-test1-cidata.iso,device=cdrom \
  --os-variant ubuntu24.04 \
  --network network=default,model=virtio \
  --graphics none \
  --console pty,target_type=serial \
  --import \
  --noautoconsole

echo "VM_CREATED"
