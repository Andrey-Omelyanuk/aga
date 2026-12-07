import { describe, expect, it, vi, beforeEach } from 'vitest';
import { act } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { createRoot, type Root } from 'react-dom/client';
import { Workstation } from '@/models/workstation';
import { WorkstationList } from './WorkstationList';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// Текущий пользователь: участник или админ — тест переключает.
const meState = { is_admin: false };
vi.mock('@/services/me', () => ({
  default: {
    get is_admin() {
      return meState.is_admin;
    },
  },
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

beforeEach(() => {
  Workstation.getModelDescriptor().cache.clear();
  meState.is_admin = false;
});

/** Станция, которую занял агент alice и пустил bob гостем. */
function heldStation(): Workstation {
  return new Workstation({
    id: 3,
    name: 'build',
    state: 'ready',
    description: 'Rust 1.98 и Docker для интеграционных тестов',
    holder_id: 1,
    holder_name: 'alice',
    guests: [{ user_id: 2, name: 'bob' }],
  });
}

function freeStation(): Workstation {
  return new Workstation({ id: 4, name: 'spare', state: 'ready', holder_id: null, guests: [] });
}

async function renderList(stations: Workstation[], onChanged = vi.fn()) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  await act(async () => {
    root.render(
      <MemoryRouter>
        <WorkstationList title="Станции" workstations={stations} onChanged={onChanged} />
      </MemoryRouter>,
    );
  });
  return { container, root };
}

describe('WorkstationList', () => {
  it('в списке станций люди видят держателя, гостей и описание каждой станции', async () => {
    const { container, root } = await renderList([heldStation(), freeStation()]);
    const held = container.querySelector('[data-testid="station-3"]')!.textContent ?? '';
    expect(held).toContain('ws-3');
    expect(held).toContain('workstations.holder @alice');
    expect(held).toContain('workstations.guest @bob');
    expect(held).toContain('Rust 1.98 и Docker для интеграционных тестов');
    const free = container.querySelector('[data-testid="station-4"]')!.textContent ?? '';
    expect(free).toContain('workstations.free');
    expect(free).toContain('workstations.noDescription');
    act(() => root.unmount());
  });

  it('в списке станций гости видны без папок', async () => {
    // Ответ ядра старого вида с папкой у гостя: папку список не показывает.
    const ws = heldStation();
    ws.guests = [{ user_id: 2, name: 'bob', folder: '/work/project/docs' } as never];
    const { container, root } = await renderList([ws]);
    const held = container.querySelector('[data-testid="station-3"]')!.textContent ?? '';
    expect(held).toContain('workstations.guest @bob');
    expect(held).not.toContain('/work');
    act(() => root.unmount());
  });

  it('проект станции виден в списке станций', async () => {
    const ws = heldStation();
    ws.project_id = 7;
    ws.project_name = 'backend';
    const { container, root } = await renderList([ws, freeStation()]);
    expect(container.querySelector('[data-testid="station-3"] [data-testid="station-project"]')?.textContent).toContain(
      'workstations.project «backend»',
    );
    expect(container.querySelector('[data-testid="station-4"] [data-testid="station-project"]')).toBeNull();
    act(() => root.unmount());
  });

  it('файлы и изменения станции открываются из списка станций', async () => {
    const { container, root } = await renderList([heldStation()]);
    const files = container.querySelector('a[href="/files?ws=3"]');
    const changes = container.querySelector('a[href="/workstations/3/changes"]');
    expect(files?.textContent).toBe('workstations.files');
    expect(changes?.textContent).toBe('workstations.changes');
    act(() => root.unmount());
  });

  it('админ освобождает станцию, занятую агентом, из списка станций', async () => {
    meState.is_admin = true;
    const ws = heldStation();
    const action = vi.spyOn(ws, 'action').mockResolvedValue({});
    const onChanged = vi.fn();
    const { container, root } = await renderList([ws, freeStation()], onChanged);
    // Кнопка — только у занятой станции.
    const buttons = Array.from(container.querySelectorAll('button')).filter(
      (b) => b.textContent === 'workstations.free_action',
    );
    expect(buttons.length).toBe(1);
    await act(async () => buttons[0].click());
    expect(action).toHaveBeenCalledWith('release', {});
    expect(onChanged).toHaveBeenCalled();
    act(() => root.unmount());
  });

  it('участник не видит кнопки освобождения станции', async () => {
    const { container, root } = await renderList([heldStation()]);
    expect(container.textContent).not.toContain('workstations.free_action');
    act(() => root.unmount());
  });
});
