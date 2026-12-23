#!/bin/sh
# Воркстейшн — машина разработчика: свой Docker (DinD) и git-копия проекта.
# Про кластер под ничего не знает; доступ к k8s API ему не выдан.
set -e

# Окружение станции исполняет и агент-админ от root: писать туда может только
# root, а каталоги нового тома открыты всем.
mkdir -p /etc/aga
chown root:root /etc/aga
chmod 755 /etc/aga

# Собственный Docker-демон воркстейшна (DinD). MTU — как у сети пода: с 1500 по
# умолчанию большие пакеты из контейнеров станции не проходили бы в сеть
# кластера.
# Протухшие pid-файлы от прошлого запуска: контейнер может перезапуститься со
# своей файловой системой, а dockerd убивается без уборки (PID 1 — sh, SIGTERM
# не ловит). Увидев старый containerd.pid, dockerd считает containerd запущенным
# и ждёт его до таймаута — станция не поднимается. Образ docker:dind убирает их
# в своём entrypoint, мы его обходим — убираем сами.
rm -f /var/run/docker.pid /var/run/docker/containerd/containerd.pid
dockerd --mtu "$(cat /sys/class/net/eth0/mtu)" >/var/log/dockerd.log 2>&1 &
i=0
until docker info >/dev/null 2>&1; do
  i=$((i + 1))
  if [ "$i" -gt 120 ]; then
    echo "dockerd failed to start" >&2
    cat /var/log/dockerd.log >&2
    exit 1
  fi
  sleep 1
done

# /work — рабочая папка станции на её томе, принадлежит пользователю станции aga
# (uid 1000). Проект ставит агент-админ; пока его нет, /work/project — пустое
# git-репо. SSH-ключа aga на станции нет: git проектов станция берёт из ядра с
# доступом команды агента.
mkdir -p /work
chown 1000:1000 /work
chmod 755 /work
cd /work
if [ ! -d project/.git ]; then
  git init -q project
  git -C project -c user.name=aga -c user.email=dev@aga commit -q --allow-empty -m init
  chown -R 1000:1000 project
fi

echo "workstation ready"
# PID 1 — сам sleep: перезапуск станции (aga-restart) останавливает всё,
# кроме PID 1, и станция при этом не гаснет.
touch /run/aga-restart.done
exec sleep infinity
