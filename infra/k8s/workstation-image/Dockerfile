FROM docker:27-dind

# bash — оболочка команд агентов; acl — права обычных агентов на выданные им
# папки: у каждого свой пользователь станции (main/src/scope.rs).
RUN apk add --no-cache git ca-certificates curl bash acl

# CLI `aga`: файлы ядра (проекта, чата, личные) со станции через ядро — с
# доступом, который рантайм выдаёт команде агента (AGA_URL, AGA_TOKEN).
COPY aga /usr/local/bin/aga
# Перезапуск станции с новым окружением проекта (зовёт ядро; файлы остаются).
COPY aga-restart /usr/local/bin/aga-restart
RUN chmod +x /usr/local/bin/aga /usr/local/bin/aga-restart

# Пользователь воркстейшна (uid 1000) с домашним каталогом: от него идут
# служебные команды ядра (просмотр файлов и изменений людьми).
RUN adduser -D -u 1000 -h /home/aga aga

COPY entrypoint.sh /entrypoint.sh
RUN chmod +x /entrypoint.sh

# docker:dind по умолчанию стартует dockerd; здесь воркстейшн сам управляет
# своим демоном и подготавливает проект.
ENTRYPOINT []
CMD ["/entrypoint.sh"]