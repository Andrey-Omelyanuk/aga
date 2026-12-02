import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { createRoot } from 'react-dom/client';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// Станции двух «разных проектов» — раньше страница делила их на два списка.
const stations = [
  { id: 1, name: 'a', state: 'ready', description: '', holder_id: null, holder_name: null, guests: [], isFree: true, isReady: true, handle: 'ws-1' },
  { id: 2, name: 'b', state: 'ready', description: '', holder_id: 5, holder_name: 'alice', guests: [], isFree: false, isReady: true, handle: 'ws-2' },
];

vi.mock('@/utils/mobx', () => ({
  useQuery: () => [{ items: stations, shadowLoad: vi.fn() }, Promise.resolve(true)],
}));
vi.mock('@/components/core/Page', () => ({
  Page: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
}));
vi.mock('@/services/me', () => ({ default: { is_admin: false } }));

import WorkstationsPage from './workstations';

describe('WorkstationsPage', () => {
  it('список станций один, без деления на станции текущего проекта и остальные', async () => {
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(
        <MemoryRouter>
          <WorkstationsPage />
        </MemoryRouter>,
      );
    });
    const headings = Array.from(container.querySelectorAll('h3')).map((h) => h.textContent);
    expect(headings).toEqual(['workstations.allWorkstations (2)']);
    expect(container.querySelector('[data-testid="station-1"]')).not.toBeNull();
    expect(container.querySelector('[data-testid="station-2"]')).not.toBeNull();
    expect(container.textContent).not.toContain('onCurrentProject');
    act(() => root.unmount());
  });
});
