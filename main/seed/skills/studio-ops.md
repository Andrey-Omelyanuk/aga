Проект `blog` — видеоблог в `/work/project`: сценарии, планы и программа монтажа. Запускать и публиковать в нём нечего.
- Поставить проект: `install_project`. Сразу задай станции автора коммитов, иначе git не даст ботам закоммитить: `git config --system user.name studio && git config --system user.email studio@aga.local`.
- Инструменты: `apk add --no-cache ffmpeg python3 font-dejavu`. Проверить: `cd /work/project && python3 -m unittest`.
- Отрезки (`clips/`) и ролики (`out/`) в git не попадают. Кончилось место — `out/` можно очистить, `clips/` — только по прямой просьбе.
- Доступ выдавай к той папке, которую просят, не шире.
