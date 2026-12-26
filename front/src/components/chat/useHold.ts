import { useEffect, useRef, type PointerEvent, type RefObject } from 'react';

/** Поле, с которым работали последним: на странице их бывает два — чата и нити,
 *  а клавиша одна. Помним поле, а не смотрим на фокус: клик по ленте его уводит. */
let lastInput: HTMLElement | null = null;

/** Удержание кнопки или Ctrl+Пробела: `start` — нажали, `stop` — отпустили.
 *  Отпускание ловит окно: указатель за это время мог уйти с кнопки. Ушли из
 *  самого окна — тоже `stop`: отпускание клавиши туда уже не придёт. */
export function useHold(input: RefObject<HTMLElement>, start: () => void, stop: () => void) {
  const held = useRef<'pointer' | 'key' | null>(null);
  const actions = useRef({ start, stop });
  actions.current = { start, stop };

  const begin = (by: 'pointer' | 'key') => {
    if (held.current) return;
    held.current = by;
    actions.current.start();
  };

  useEffect(() => {
    const own = input.current;
    const remember = () => {
      lastInput = own;
    };
    remember();

    const end = () => {
      if (!held.current) return;
      held.current = null;
      actions.current.stop();
    };
    const onPointerEnd = () => {
      if (held.current === 'pointer') end();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.code !== 'Space') return;
      if (held.current === 'key') {
        // Автоповтор. Ctrl могли отпустить раньше — тогда он печатал бы пробелы.
        e.preventDefault();
        return;
      }
      if (!e.ctrlKey || e.shiftKey || e.altKey || e.metaKey || e.repeat) return;
      if (lastInput !== own && lastInput?.isConnected) return;
      e.preventDefault();
      begin('key');
    };
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.code !== 'Space' || held.current !== 'key') return;
      // Иначе Firefox нажмёт кнопку, на которой стоит фокус.
      e.preventDefault();
      end();
    };

    own?.addEventListener('focus', remember);
    window.addEventListener('pointerup', onPointerEnd);
    window.addEventListener('pointercancel', onPointerEnd);
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    window.addEventListener('blur', end);
    return () => {
      own?.removeEventListener('focus', remember);
      window.removeEventListener('pointerup', onPointerEnd);
      window.removeEventListener('pointercancel', onPointerEnd);
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
      window.removeEventListener('blur', end);
    };
  }, [input]);

  return {
    onPointerDown: (e: PointerEvent) => {
      if (e.button === 0) begin('pointer');
    },
  };
}
