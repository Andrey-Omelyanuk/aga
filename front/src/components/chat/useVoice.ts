import { useEffect, useRef, useState } from 'react';

/** Форматы записи: браузер берёт первый, который умеет. Ogg — раньше webm:
 *  Firefox умеет оба, но в его webm нет длительности, и плеер её не покажет.
 *  Расширение важно: по нему ядро узнаёт звук (`.webm` оно считает видео). */
const FORMATS = [
  { type: 'audio/ogg;codecs=opus', ext: 'ogg' },
  { type: 'audio/webm;codecs=opus', ext: 'weba' },
  { type: 'audio/mp4', ext: 'm4a' },
];

/** Речи хватает, а час записи не упирается в предел сервисов распознавания
 *  (у OpenAI — 25 МБ). */
const BITS_PER_SECOND = 32_000;

/** Короче — не речь, а случайное нажатие. */
const MIN_MS = 500;

/** `voice-2026-12-25-15-30-12.weba` — по местному времени. */
const voiceName = (ext: string) => `voice-${new Date().toLocaleString('sv').replace(/\D/g, '-')}.${ext}`;

/** Запись голоса с микрофона от `start` до `stop`. `start` отказывает, если
 *  микрофона нет или его не разрешили; `onRecorded` получает готовую запись.
 *  `stop` раньше, чем набралось на речь (или пока человек разрешал микрофон), —
 *  записи нет, зовётся `onTooShort`. Ушли со страницы — микрофон выключается, а
 *  недописанное пропадает. */
export function useVoice(onRecorded: (voice: File) => void, onTooShort: () => void) {
  const recorder = useRef<MediaRecorder | null>(null);
  const wanted = useRef(false);
  const gone = useRef(false);
  const [startedAt, setStartedAt] = useState<number | null>(null);
  const [seconds, setSeconds] = useState(0);

  const stop = () => {
    wanted.current = false;
    if (recorder.current?.state === 'recording') recorder.current.stop();
  };

  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
      stop();
    };
  }, []);

  useEffect(() => {
    if (startedAt === null) return;
    const timer = setInterval(() => setSeconds((Date.now() - startedAt) / 1000), 500);
    return () => clearInterval(timer);
  }, [startedAt]);

  const start = async () => {
    wanted.current = true;
    const format = FORMATS.find((f) => MediaRecorder.isTypeSupported(f.type));
    if (!format) throw new Error('no supported audio format');
    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    const release = () => stream.getTracks().forEach((track) => track.stop());
    // Пока человек разрешал микрофон, чат могли закрыть.
    if (gone.current) return release();
    if (!wanted.current) {
      release();
      return onTooShort();
    }
    const began = Date.now();
    const parts: Blob[] = [];
    const recording = new MediaRecorder(stream, { mimeType: format.type, audioBitsPerSecond: BITS_PER_SECOND });
    recording.ondataavailable = (e) => parts.push(e.data);
    // Срабатывает и сам, если микрофон отключили: записанное не пропадает.
    recording.onstop = () => {
      release();
      if (gone.current) return;
      setStartedAt(null);
      if (Date.now() - began < MIN_MS) return onTooShort();
      onRecorded(new File(parts, voiceName(format.ext), { type: format.type }));
    };
    recording.start();
    recorder.current = recording;
    setSeconds(0);
    setStartedAt(began);
  };

  return { recording: startedAt !== null, seconds, start, stop };
}
