import { act } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import preferences from '@/services/preferences';
import { click, render } from '@/test/render';
import { Fold } from './Fold';

const { http } = vi.hoisted(() => ({ http: { put: vi.fn() } }));
vi.mock('@/services/http', () => ({ default: http }));

const show = (openByDefault = false) => {
  const { container, unmount } = render(
    <Fold name="archive" openByDefault={openByDefault}>
      <summary>Архив</summary>
    </Fold>,
  );
  const details = container.querySelector('details')!;
  return { details, unmount, toggle: () => click(container.querySelector('summary')!) };
};

describe('Fold', () => {
  beforeEach(() => preferences.load());

  it('выбор уходит в ядро и переживает новую отрисовку', async () => {
    http.put.mockResolvedValue({});
    const { details, toggle, unmount } = show();
    expect(details.open).toBe(false);
    await toggle();
    await vi.waitFor(() =>
      expect(http.put).toHaveBeenCalledWith('/users/me/preferences/fold-archive', { value: true }),
    );
    unmount();
    expect(show().details.open).toBe(true);
  });

  it('свёрнутое человеком не раскрывается само', () => {
    act(() => preferences.load({ 'fold-archive': false }));
    expect(show(true).details.open).toBe(false);
  });

  it('раскрытое по умолчанию — не выбор человека: в ядро не уходит', async () => {
    http.put.mockClear();
    const { details } = show(true);
    expect(details.open).toBe(true);
    await act(async () => void (await new Promise((done) => setTimeout(done, 20))));
    expect(http.put).not.toHaveBeenCalled();
  });

  it('ядро не ответило — блок всё равно сворачивается', async () => {
    http.put.mockRejectedValue(new Error('нет связи'));
    const { details, toggle } = show(true);
    await toggle();
    await vi.waitFor(() => expect(preferences.get('fold-archive')).toBe(false));
    expect(details.open).toBe(false);
  });
});
