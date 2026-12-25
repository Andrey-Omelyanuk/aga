#!/usr/bin/env python3
"""Монтаж ролика из снятых отрезков по плану (формат плана — README.md).

    python3 montage.py info   <отрезок>...        что в отрезке: длина, паузы, смены кадра
    python3 montage.py speech <отрезок>...        что в отрезке говорят и когда
    python3 montage.py check  <план.json>         ошибки плана и раскладка ролика по времени
    python3 montage.py build  <план.json> [ролик] собрать; по умолчанию — out/<папка плана>.mp4
"""

import hashlib
import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

# Громкость речи и всего ролика, LUFS: к этой же приводит звук YouTube.
LOUDNESS = -14
# Тише этого — не речь, а шум записи: сильнее не усиливаем, иначе он станет слышен.
MAX_GAIN = 20
# Станция видит все ядра узла, а получает два: без предела x264 заводит десятки
# потоков, и они съедают её память.
THREADS = "2"
MAX_TEXT = 120
# Пауза, с которой начинается новая фраза, секунды: между словами фразы она короче.
PHRASE_GAP = 0.35
# Говорят и без пауз: фразу длиннее, секунды, делим — иначе её не разрезать.
MAX_PHRASE = 8
# Ядро ждёт расшифровку пять минут, а локальный Whisper считает минуту речи полминуты.
MAX_SPEECH = 180
# На столько распознавание ошибается во времени слова.
WORD_SLACK = 0.1

PLAN_FIELDS = {"size", "fps", "music", "clips"}
CLIP_FIELDS = {"scene", "file", "from", "to", "text", "fill", "mute"}
MUSIC_FIELDS = {"file", "under"}


class PlanError(Exception):
    """Ошибка, которую исправляет тот, кто ведёт план: показываем без traceback."""


def run(*args, cwd=None):
    try:
        done = subprocess.run(args, cwd=cwd, capture_output=True, text=True, errors="replace")
    except FileNotFoundError:
        if args[0] == "aga":
            raise PlanError("речь расшифровывает команда aga, она есть только на станции")
        raise PlanError(f"на станции нет {args[0]} — его ставит агент-админ: apk add ffmpeg")
    if done.returncode:
        raise PlanError(f"{args[0]}: {done.stderr.strip()[-1500:].removeprefix(args[0] + ': ')}")
    return done


def ffmpeg(*args, cwd=None):
    return run("ffmpeg", "-hide_banner", "-nostdin", "-y", *args, cwd=cwd).stderr


def seconds(value):
    """«1:02.5», «62.5» или число — в секунды."""
    if isinstance(value, bool) or not re.fullmatch(r"(\d+:){0,2}\d+(\.\d+)?", str(value)):
        raise ValueError(value)
    total = 0.0
    for part in str(value).split(":"):
        total = total * 60 + float(part)
    return total


def clock(value):
    tenths = round(value * 10)
    return f"{tenths // 600}:{tenths % 600 / 10:04.1f}"


def probe(path):
    """Длина, размер кадра (как его видит зритель), частота и есть ли звук."""
    out = run("ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json", path).stdout
    data = json.loads(out)
    streams = data.get("streams", [])
    audio = any(s["codec_type"] == "audio" for s in streams)
    length = float(data.get("format", {}).get("duration", 0))
    video = next((s for s in streams if s["codec_type"] == "video"), None)
    if not video:
        return {"length": length, "audio": audio, "video": False}
    width, height = video["width"], video["height"]
    # Телефон пишет вертикальное видео лежачим и с пометкой «повернуть».
    turn = next((d["rotation"] for d in video.get("side_data_list", []) if "rotation" in d), 0)
    if int(turn) % 180:
        width, height = height, width
    top, bottom = (video.get("avg_frame_rate") or "0/1").split("/")
    fps = float(top) / float(bottom) if float(bottom) else 0
    return {"length": length, "audio": audio, "video": True, "width": width, "height": height, "fps": fps}


def loudness(path, start=0.0, length=None):
    """Громкость куска в LUFS; None — тишина."""
    cut = ["-ss", str(start)] + (["-t", str(length)] if length else [])
    log = ffmpeg(*cut, "-i", path, "-map", "0:a:0", "-af", "loudnorm=print_format=json", "-f", "null", "-")
    value = float(json.loads(log[log.rindex("{"):log.rindex("}") + 1])["input_i"])
    return value if value > -70 else None


def pauses(path, level):
    """Паузы на записи громкости `level`: (начало, конец)."""
    # Порог — от громкости самой записи: у телефона шумит и тишина.
    log = ffmpeg("-i", path, "-map", "0:a:0", "-af", f"silencedetect=noise={level - 18}dB:d=0.4", "-f", "null", "-")
    starts = [float(v) for v in re.findall(r"silence_start: (-?[\d.]+)", log)]
    ends = [float(v) for v in re.findall(r"silence_end: ([\d.]+)", log)] + [probe(path)["length"]]
    found = []
    for start, end in zip(starts, ends):
        # Щелчок посреди тишины паузу не прерывает.
        if found and start - found[-1][1] < 0.1:
            start = found.pop()[0]
        found.append((max(start, 0), end))
    return found


# --- info


def info(path):
    if not os.path.isfile(path):
        raise PlanError(f"нет файла {path}")
    about = probe(path)
    if not about["video"]:
        return f"{path}\n  длина {clock(about['length'])}, только звук"
    side = "вертикальный" if about["height"] > about["width"] else "горизонтальный"
    if about["height"] == about["width"]:
        side = "квадратный"
    lines = [
        path,
        f"  длина {clock(about['length'])}, кадр {about['width']}x{about['height']} ({side}), "
        f"{about['fps']:.0f} к/с, {'звук есть' if about['audio'] else 'без звука'}",
    ]
    if about["audio"]:
        level = loudness(path)
        if level is None:
            lines.append("  на записи тишина")
        else:
            shown = ", ".join(f"{clock(start)}–{clock(end)}" for start, end in pauses(path, level))
            lines.append(f"  паузы: {shown or 'нет'}")
    # Второй раз — с растянутым контрастом: в тёмной съёмке смена кадра иначе не видна.
    find = (
        "[0:v:0]scale=320:-2,split[a][b];[a]scdet=threshold=12,nullsink;"
        "[b]normalize=smoothing=0,scdet=threshold=9[v]"
    )
    log = ffmpeg("-i", path, "-filter_complex", find, "-map", "[v]", "-f", "null", "-")
    cuts = sorted(float(v) for v in re.findall(r"lavfi\.scd\.time: ([\d.]+)", log))
    # Первый кадр — не смена; вспышка на стыке даёт две подряд.
    cuts = [clock(at) for at, before in zip(cuts, [0.0, *cuts]) if at - before > 0.1]
    lines.append(f"  смены кадра: {', '.join(cuts) or 'нет'}")
    return "\n".join(lines)


# --- речь


def cache_of(path):
    """Расшифровка лежит рядом с отрезком; с точки — чтобы `clips/*` её не брал."""
    return os.path.join(os.path.dirname(path), f".{os.path.basename(path)}.speech.json")


def digest(path):
    with open(path, "rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def known_words(path):
    """Слова отрезка, если его уже расшифровали и с тех пор он не менялся."""
    try:
        with open(cache_of(path), encoding="utf-8") as file:
            saved = json.load(file)
        return saved["words"] if saved["clip"] == digest(path) else None
    except (OSError, ValueError, KeyError):
        return None


def speech_parts(path, length):
    """Границы частей длинной записи — посреди пауз, чтобы не разрезать слово."""
    edges = [0.0]
    if length > MAX_SPEECH:
        level = loudness(path)
        middles = [(start + end) / 2 for start, end in pauses(path, level)] if level is not None else []
        while length - edges[-1] > MAX_SPEECH:
            last = edges[-1] + MAX_SPEECH
            edges.append(max((at for at in middles if last - MAX_SPEECH / 2 < at <= last), default=last))
    return list(zip(edges, [*edges[1:], length]))


def words(path):
    """Слова отрезка со временем: (начало, конец, слово)."""
    if not os.path.isfile(path):
        raise PlanError(f"нет файла {path}")
    found = known_words(path)
    if found is not None:
        return found
    found = []
    about = probe(path)
    with tempfile.TemporaryDirectory() as folder:
        sound = os.path.join(folder, "speech.ogg")
        for start, end in speech_parts(path, about["length"]) if about["audio"] else []:
            # Звук, начавшийся позже картинки, дополняем тишиной: иначе время слов съедет.
            ffmpeg(
                "-ss", str(start), "-t", str(end - start), "-i", path, "-map", "0:a:0",
                "-af", "aresample=16000:async=1:first_pts=0", "-ac", "1", "-c:a", "libopus", "-b:a", "32k", sound,
            )
            for line in run("aga", "transcribe", sound).stdout.splitlines():
                begin, finish, word = line.split(" ", 2)
                found.append([round(start + float(begin), 2), round(start + float(finish), 2), word])
    try:
        with open(cache_of(path), "w", encoding="utf-8") as file:
            json.dump({"clip": digest(path), "words": found}, file, ensure_ascii=False)
    except OSError:
        pass  # Рядом писать нельзя — в следующий раз расшифруем заново.
    return found


def phrases(found):
    """Слова — во фразы: новую начинает пауза или конец предложения."""
    groups = []
    for word in found:
        if groups and word[0] - groups[-1][-1][1] < PHRASE_GAP and not groups[-1][-1][2].endswith((".", "?", "!", "…")):
            groups[-1].append(word)
        else:
            groups.append([word])
    return [(part[0][0], part[-1][1], " ".join(word[2] for word in part)) for group in groups for part in shorter(group)]


def shorter(group):
    """Длинная фраза — частями: по самому большому промежутку, из равных — ближе к середине."""
    if len(group) < 2 or group[-1][1] - group[0][0] <= MAX_PHRASE:
        return [group]
    gap = lambda at: round(group[at][0] - group[at - 1][1], 1)
    at = max(range(1, len(group)), key=lambda at: (gap(at), -abs(at - len(group) / 2)))
    return shorter(group[:at]) + shorter(group[at:])


def speech(path):
    lines = [f"  {clock(start)}–{clock(end)}  {text}" for start, end, text in phrases(words(path))]
    return "\n".join([path, *(lines or ["  речи нет"])])


# --- план


def read_plan(path):
    """План с посчитанными временами. Все ошибки — сразу: правят их за один раз."""
    try:
        with open(path, encoding="utf-8") as file:
            plan = json.load(file)
    except OSError as error:
        raise PlanError(f"план не открылся: {error}")
    except json.JSONDecodeError as error:
        raise PlanError(f"план не читается, строка {error.lineno}: {error.msg}")
    if not isinstance(plan, dict):
        raise PlanError("план — объект с полем clips")

    errors = [f"неизвестное поле «{name}»" for name in sorted(plan.keys() - PLAN_FIELDS)]
    size = re.fullmatch(r"(\d+)x(\d+)", str(plan.get("size", "1080x1920")))
    width, height = map(int, size.groups()) if size else (0, 0)
    if not size or width % 2 or height % 2 or not 200 <= min(width, height) <= max(width, height) <= 3840:
        errors.append("size — чётные ширина и высота от 200 до 3840, например 1080x1920")
    fps = plan.get("fps", 30)
    if fps not in (24, 25, 30, 50, 60):
        errors.append("fps — 24, 25, 30, 50 или 60")

    clips = plan.get("clips")
    if not isinstance(clips, list) or not clips:
        errors.append("clips — непустой список кусков")
        clips = []
    known = {}
    parsed = []
    for number, clip in enumerate(clips, 1):
        problems, ready = read_clip(clip, known)
        errors += [f"кусок {number}: {problem}" for problem in problems]
        parsed.append(ready)

    music = plan.get("music")
    if music is not None:
        errors += [f"музыка: {problem}" for problem in read_music(music, known)]
    if errors:
        raise PlanError("план не собрать:\n" + "\n".join(f"- {error}" for error in errors))
    if music:
        # Без речи музыка — единственный звук ролика: тише неё быть нечему.
        music = {"under": 18 if any(clip["sound"] for clip in parsed) else 0, **music}
    return {"width": width, "height": height, "fps": fps, "clips": parsed, "music": music}


def look(path, known):
    """Файл из плана: (что в нём, ошибка). Один отрезок в плане бывает много раз."""
    if path not in known:
        if not isinstance(path, str) or not os.path.isfile(path):
            known[path if isinstance(path, str) else ""] = (None, f"нет файла {path}")
            return None, f"нет файла {path}"
        try:
            known[path] = (probe(path), None)
        except PlanError:
            known[path] = (None, f"{path} — не видео и не звук")
    return known[path]


def read_clip(clip, known):
    if not isinstance(clip, dict):
        return ["это не объект"], None
    errors = [f"неизвестное поле «{name}»" for name in sorted(clip.keys() - CLIP_FIELDS)]
    about, problem = look(clip.get("file"), known)
    if about and not about["video"]:
        about, problem = None, f"в {clip['file']} нет видео"
    if problem:
        errors.append(problem)
    times = {}
    for name in ("from", "to"):
        try:
            times[name] = seconds(clip[name]) if name in clip else None
        except ValueError:
            errors.append(f"{name} — время вида 0:07.5, а не «{clip[name]}»")
    text = clip.get("text", "")
    if not isinstance(text, str) or len(text) > MAX_TEXT:
        errors.append(f"text — строка до {MAX_TEXT} знаков: длиннее за кусок не прочесть")
    for name in ("fill", "mute"):
        if not isinstance(clip.get(name, False), bool):
            errors.append(f"{name} — true или false")
    if len(times) < 2 or not about:
        return errors, None
    start = times["from"] or 0.0
    end = about["length"] if times["to"] is None else times["to"]
    # Длина в плане округлена до десятых — на столько можно и промахнуться.
    if max(start, end) > about["length"] + 0.1:
        errors.append(f"{clip['file']} длится {clock(about['length'])}, а нужно до {clock(max(start, end))}")
    elif end - start < 0.2:
        errors.append(f"от {clock(start)} до {clock(end)} — короче 0,2 секунды")
    if errors:
        return errors, None
    return [], {
        "scene": clip.get("scene"),
        "file": clip["file"],
        "from": start,
        "length": min(end, about["length"]) - start,
        "text": text.strip(),
        "fill": clip.get("fill", False),
        "sound": about["audio"] and not clip.get("mute", False),
    }


def read_music(music, known):
    if not isinstance(music, dict):
        return ["это не объект с полем file"]
    errors = [f"неизвестное поле «{name}»" for name in sorted(music.keys() - MUSIC_FIELDS)]
    about, problem = look(music.get("file"), known)
    if about and not about["audio"]:
        problem = f"в {music['file']} нет звука"
    if problem:
        errors.append(problem)
    under = music.get("under", 18)
    if isinstance(under, bool) or not isinstance(under, (int, float)) or not 0 <= under <= 40:
        errors.append("under — на сколько децибел музыка тише речи, от 0 до 40")
    return errors


def said(clip, found):
    """Что говорят в куске: (текст, слова, которые он обрывает)."""
    begin, finish = clip["from"], clip["from"] + clip["length"]
    # Слово попало в кусок, если в нём его середина.
    inside = [word for start, end, word in found if begin <= (start + end) / 2 < finish]
    torn = [
        f"«{word}» ({clock(start)}–{clock(end)})"
        for start, end, word in found
        if any(start + WORD_SLACK < edge < end - WORD_SLACK for edge in (begin, finish))
    ]
    return " ".join(inside), torn


def timeline(plan):
    """Что и когда идёт в ролике: по времени из замечания находят кусок плана."""
    lines, notes, start = [], [], 0.0
    heard = {clip["file"]: known_words(clip["file"]) for clip in plan["clips"] if clip["sound"]}
    for number, clip in enumerate(plan["clips"], 1):
        end = start + clip["length"]
        scene = f", сцена {clip['scene']}" if clip["scene"] is not None else ""
        text = f" — «{clip['text']}»" if clip["text"] else ""
        lines.append(
            f"{clock(start)}–{clock(end)}  кусок {number}{scene}: {clip['file']} "
            f"с {clock(clip['from'])} до {clock(clip['from'] + clip['length'])}{text}"
        )
        if clip["sound"] and heard[clip["file"]]:
            talk, torn = said(clip, heard[clip["file"]])
            if talk:
                lines.append(f"    говорят: {talk}")
            notes += [f"кусок {number} обрывает {word}: сдвинь from или to" for word in torn]
        start = end
    unheard = [name for name, found in heard.items() if found is None]
    if unheard:
        notes.append(f"речь не расшифрована: python3 montage.py speech {' '.join(map(shlex.quote, unheard))}")
    return "\n".join([*lines, f"длина ролика {clock(start)}", *notes])


# --- сборка


def subtitles(plan, text, length):
    """Подпись как субтитры ASS: перенос по словам и центр считает libass."""
    width, height = plan["width"], plan["height"]
    margin = round(width * 0.08)
    size = round(min(width, height) * 0.075)
    # Слово libass не переносит: самое длинное обязано влезть в строку целиком.
    longest = max(map(len, text.split()))
    size = min(size, int((width - 2 * margin) / (longest * 0.85)))
    # Снизу кадр закрывают кнопки и подписи самих площадок.
    bottom = round(height * 0.18)
    # Тире не начинает строку: \\h — неразрывный пробел.
    shown = text.replace("\\", "/").replace("{", "(").replace("}", ")").replace("\n", "\\N").replace(" —", "\\h—")
    end = f"{int(length // 3600)}:{int(length // 60 % 60):02}:{length % 60 + 1:05.2f}"
    return (
        f"[Script Info]\nScriptType: v4.00+\nPlayResX: {width}\nPlayResY: {height}\nWrapStyle: 0\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, OutlineColour, BackColour, Bold, "
        "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
        f"Style: Text,DejaVu Sans,{size},&H00FFFFFF,&H00000000,&H00000000,-1,"
        f"1,{max(2, size // 16)},0,2,{margin},{margin},{bottom},1\n"
        "[Events]\nFormat: Layer, Start, End, Style, Text\n"
        f"Dialogue: 0,0:00:00.00,{end},Text,{shown}\n"
    )


def build_clip(plan, clip, number, folder):
    """Один кусок: к общему кадру, частоте и громкости. Звук — PCM: у AAC на стыках щелчки."""
    width, height, fps = plan["width"], plan["height"], plan["fps"]
    frames = max(1, round(clip["length"] * fps))
    length = frames / fps
    base = f"[0:v:0]fps={fps},scale='trunc(iw*sar/2)*2:ih',setsar=1"
    if clip["fill"]:
        video = f"{base},scale={width}:{height}:force_original_aspect_ratio=increase,crop={width}:{height}"
    else:
        # Поля закрывает размытая копия кадра; размываем уменьшенную — это в разы быстрее.
        small = f"{width // 8 * 2}:{height // 8 * 2}"
        video = (
            f"{base},split[a][b];"
            f"[a]scale={small}:force_original_aspect_ratio=increase,crop={small},gblur=sigma=12,"
            f"eq=brightness=-0.12,scale={width}:{height},setsar=1[back];"
            f"[b]scale={width}:{height}:force_original_aspect_ratio=decrease:force_divisible_by=2[front];"
            "[back][front]overlay=(W-w)/2:(H-h)/2"
        )
    if clip["text"]:
        with open(os.path.join(folder, f"{number}.ass"), "w", encoding="utf-8") as file:
            file.write(subtitles(plan, clip["text"], length))
        video += f",ass={number}.ass"
    # Видео в отрезке бывает короче звука: недостающее — последний кадр.
    video += ",tpad=stop_mode=clone:stop=-1,setsar=1,format=yuv420p[v]"

    level = loudness(clip["file"], clip["from"], length) if clip["sound"] else None
    source = ["-ss", str(clip["from"]), "-i", os.path.abspath(clip["file"])]
    if level is None:
        source += ["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo"]
        audio = "[1:a]anull[s]"
    else:
        gain = min(LOUDNESS - level, MAX_GAIN)
        audio = f"[0:a:0]aresample=48000,aformat=channel_layouts=stereo,volume={gain:.2f}dB,alimiter=limit=0.84:level=0,apad[s]"
    name = f"{number}.mov"
    ffmpeg(
        "-filter_complex_threads", THREADS, *source, "-filter_complex", f"{video};{audio}",
        "-map", "[v]", "-map", "[s]", "-frames:v", str(frames), "-t", f"{length:.6f}",
        # 8 Мбит/с — ролик до трёх минут укладывается в предел файла чата, 200 МБ.
        "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-maxrate", "8M", "-bufsize", "16M",
        "-threads", THREADS, "-c:a", "pcm_s16le", "-ar", "48000", name,
        cwd=folder,
    )
    return name, length


def build(plan_path, out=None):
    plan = read_plan(plan_path)
    out = out or os.path.join("out", os.path.basename(os.path.dirname(os.path.abspath(plan_path))) + ".mp4")
    os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
    with tempfile.TemporaryDirectory(dir=os.path.dirname(os.path.abspath(out))) as folder:
        parts = [build_clip(plan, clip, number, folder) for number, clip in enumerate(plan["clips"], 1)]
        total = sum(length for _, length in parts)
        with open(os.path.join(folder, "list.txt"), "w", encoding="utf-8") as file:
            file.writelines(f"file '{name}'\n" for name, _ in parts)
        source = ["-f", "concat", "-i", "list.txt"]
        if plan["music"]:
            path = plan["music"]["file"]
            level = loudness(path)
            gain = LOUDNESS - plan["music"]["under"] - (LOUDNESS if level is None else level)
            fade = min(1.5, total / 4)
            source += ["-stream_loop", "-1", "-i", os.path.abspath(path)]
            audio = (
                f"[1:a:0]aresample=48000,aformat=channel_layouts=stereo,volume={gain:.2f}dB,"
                f"atrim=0:{total:.6f},afade=t=out:st={total - fade:.3f}:d={fade:.3f}[m];"
                "[0:a][m]amix=inputs=2:duration=first:normalize=0,alimiter=limit=0.84:level=0[s]"
            )
        else:
            audio = "[0:a]anull[s]"
        ffmpeg(
            *source, "-filter_complex", audio, "-map", "0:v", "-map", "[s]", "-c:v", "copy",
            "-c:a", "aac", "-b:a", "192k", "-t", f"{total:.6f}", "-movflags", "+faststart", "ready.mp4",
            cwd=folder,
        )
        # Недособранный ролик не должен лечь поверх прежнего.
        os.replace(os.path.join(folder, "ready.mp4"), out)
    return f"{timeline(plan)}\nготово: {out}, {os.path.getsize(out) / 1e6:.1f} МБ"


def main(args):
    if len(args) >= 2 and args[0] == "info":
        with ThreadPoolExecutor(2) as pool:
            print("\n".join(pool.map(info, args[1:])))
    elif len(args) >= 2 and args[0] == "speech":
        # По одному и сразу на экран: оборвётся на лимите команды — готовое не пропадёт.
        for path in args[1:]:
            print(speech(path), flush=True)
    elif len(args) == 2 and args[0] == "check":
        print(timeline(read_plan(args[1])))
    elif len(args) in (2, 3) and args[0] == "build":
        print(build(*args[1:]))
    else:
        raise PlanError(__doc__.strip())


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except PlanError as error:
        sys.exit(str(error))
