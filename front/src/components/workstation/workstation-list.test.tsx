import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { Workstation } from '@/models/workstation';
import { WorkstationList } from './WorkstationList';
import { renderLoaded } from '@/test/render';

describe('WorkstationList', () => {
  it('команда станции видна в списке станций', async () => {
    const given = new Workstation({ id: 5, name: 'ws-5', state: 'ready', team_name: 'shop' });
    const free = new Workstation({ id: 6, name: 'ws-6', state: 'ready' });
    const { container } = await renderLoaded(
      <WorkstationList
        title="Spaces"
        workstations={[given, free]}
        selectedId={null}
        onSelect={vi.fn()}
      />,
    );
    const row = (id: number) => container.querySelector(`[data-testid="station-${id}"]`)!;
    expect(row(5).textContent).toContain('shop');
    expect(row(6).textContent).toContain('workstations.noTeam');
  });

  it('список станций как сайдбар: имя, handle, состояние; выбор отдаётся наверх', async () => {
    const ws = new Workstation({ id: 3, name: 'ws-3', state: 'ready', description: 'Rust 1.98' });
    const free = new Workstation({ id: 4, name: 'spare', state: 'down', description: '' });
    const onSelect = vi.fn();
    const { container } = await renderLoaded(
      <MemoryRouter>
        <WorkstationList
          title="Spaces"
          workstations={[ws, free]}
          selectedId={3}
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );
    const held = container.querySelector('[data-testid="station-3"]')!.textContent ?? '';
    expect(held).toContain('space-3');
    expect(held).not.toContain('ws-3');
    expect(held).toContain('ready');
    await act(async () => {
      (container.querySelector('[data-testid="station-4"]') as HTMLButtonElement).click();
    });
    expect(onSelect).toHaveBeenCalledWith(4);
    // Кнопок управления нет: каждая кнопка списка — выбор станции.
    expect([...container.querySelectorAll('button')].map((b) => b.dataset.testid)).toEqual([
      'station-3',
      'station-4',
    ]);
  });
});
