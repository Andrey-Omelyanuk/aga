import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { createRoot } from 'react-dom/client';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const openSession = vi.fn().mockResolvedValue({ id: 77 });
vi.mock('@/models/chat', () => ({
  Chat: class Chat {},
  openSession: (...args: unknown[]) => openSession(...args),
}));
vi.mock('@/utils/mobx', () => ({
  useQuery: () => [{ items: [], shadowLoad: vi.fn() }, Promise.resolve(true)],
  useInput: (create: () => unknown) => create(),
}));
vi.mock('@/components/core/Page', () => ({
  Page: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
}));
vi.mock('@/store-hooks', () => ({
  useApp: () => ({ activeProject: { value: 5, options: { items: [] } } }),
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

import SessionsPage from './sessions';

describe('SessionsPage', () => {
  it('человек открывает сессию по проекту, не выбирая станцию', async () => {
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(
        <MemoryRouter>
          <SessionsPage />
        </MemoryRouter>,
      );
    });
    // Выбора станции на странице нет.
    expect(container.querySelector('select')).toBeNull();
    const open = Array.from(container.querySelectorAll('button')).find(
      (b) => b.textContent === 'sessions.openSession',
    )!;
    await act(async () => open.click());
    expect(openSession).toHaveBeenCalledWith(5, undefined);
    act(() => root.unmount());
  });
});
