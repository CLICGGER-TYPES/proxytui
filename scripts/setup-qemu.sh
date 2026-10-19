#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"

# 从 libvirt 目录取回镜像（若存在），统一放到本目录，避免 root 权限问题
if [ -f /var/lib/libvirt/images/proxytui-test1-base.img ]; then
  sudo mv -f /var/lib/libvirt/images/proxytui-test1-base.img ./base.img
  sudo chown "$(id -u):$(id -g)" ./base.img
fi
sudo rm -f /var/lib/libvirt/images/proxytui-test1.qcow2
if [ -f /var/lib/libvirt/images/proxytui-test1-cidata.iso ]; then
  sudo mv -f /var/lib/libvirt/images/proxytui-test1-cidata.iso ./cidata.iso
  sudo chown "$(id -u):$(id -g)" ./cidata.iso
fi

if [ ! -f ./base.img ]; then
  echo "base.img 不存在"; exit 1
fi
if [ ! -f ./cidata.iso ]; then
  if [ -f ./proxytui-test1-cidata.iso ]; then
    mv -f ./proxytui-test1-cidata.iso ./cidata.iso
  else
    echo "cidata.iso 不存在"; exit 1
  fi
fi

if [ -f ./qemu.pid ] && kill -0 "$(cat ./qemu.pid)" 2>/dev/null; then
  echo "qemu 已在运行 pid=$(cat ./qemu.pid)"; exit 0
fi

rm -f ./disk.qcow2
qemu-img create -f qcow2 -F qcow2 -b "$PWD/base.img" "$PWD/disk.qcow2" 40G

qemu-system-x86_64 \
  -name proxytui-test1 \
  -enable-kvm -cpu host -smp 4 -m 4096 \
  -drive file="$PWD/disk.qcow2",if=virtio,format=qcow2 \
  -drive file="$PWD/cidata.iso",if=virtio,format=raw,readonly=on \
  -netdev user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22 \
  -device virtio-net-pci,netdev=net0 \
  -display none \
  -serial file:"$PWD/serial.log" \
  -daemonize -pidfile "$PWD/qemu.pid"

echo "QEMU_STARTED pid=$(cat ./qemu.pid)"
