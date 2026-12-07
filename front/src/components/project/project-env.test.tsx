import { describe, expect, it, vi, beforeEach } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';

vi.mock('@/services/http', () => ({
  default: { get: vi.fn(), put: vi.fn() },
  API_BASE: 'http://api.test',
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

import http from '@/services/http';
import { toaster } from '@/utils/toaster';
import { ProjectEnv } from './ProjectEnv';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function render(canSetVariables: boolean, canSetSecrets: boolean) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  await act(async () => {
    root.render(<ProjectEnv projectId={1} canSetVariables={canSetVariables} canSetSecrets={canSetSecrets} />);
  });
  return { container, root };
}

function type(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
  act(() => {
    setter.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

const button = (c: HTMLElement, label: string) =>
  [...c.querySelectorAll('button')].find((b) => b.textContent === label);

describe('ProjectEnv', () => {
  beforeEach(() => {
    vi.mocked(http.get).mockReset();
    vi.mocked(http.put).mockReset();
    vi.mocked(http.get).mockResolvedValue({
      data: [
        { name: 'API_URL', value: 'https://api', is_secret: false },
        { name: 'DB_PASSWORD', value: null, is_secret: true },
      ],
    });
  });

  it('переменные проекта видны любому участнику, у секрета — только имя', async () => {
    const { container, root } = await render(false, false);
    const text = container.textContent ?? '';
    expect(text).toContain('API_URL');
    expect(text).toContain('= https://api');
    expect(text).toContain('DB_PASSWORD');
    expect(text).toContain('projects.secret');
    // Участник вне команды ничего не задаёт.
    expect(container.querySelector('input')).toBeNull();
    act(() => root.unmount());
  });

  it('член команды задаёт переменную проекта, но не секрет', async () => {
    vi.mocked(http.put).mockResolvedValue({ data: [] });
    const { container, root } = await render(true, false);
    expect(button(container, 'projects.setSecret')).toBeUndefined();
    type(container.querySelector('input[aria-label="projects.setVariable: projects.varName"]') as HTMLInputElement, 'MODE');
    type(container.querySelector('input[aria-label="projects.setVariable: projects.varValue"]') as HTMLInputElement, 'dev');
    await act(async () => button(container, 'projects.setVariable')!.click());
    expect(http.put).toHaveBeenCalledWith('/projects/1/env/MODE', { value: 'dev' });
    act(() => root.unmount());
  });

  it('админ задаёт секрет: значение вводится скрыто', async () => {
    vi.mocked(http.put).mockResolvedValue({ data: [] });
    const { container, root } = await render(true, true);
    const value = container.querySelector('input[aria-label="projects.setSecret: projects.varValue"]') as HTMLInputElement;
    expect(value.type).toBe('password');
    type(container.querySelector('input[aria-label="projects.setSecret: projects.varName"]') as HTMLInputElement, 'TOKEN');
    type(value, 's3cr3t');
    await act(async () => button(container, 'projects.setSecret')!.click());
    expect(http.put).toHaveBeenCalledWith('/projects/1/secrets/TOKEN', { value: 's3cr3t' });
    act(() => root.unmount());
  });

  it('причину отказа видно (например, имя занято секретом)', async () => {
    vi.mocked(http.put).mockRejectedValue({ response: { status: 409, data: 'TOKEN — секрет проекта: его задаёт админ' } });
    const { container, root } = await render(true, false);
    type(container.querySelector('input[aria-label="projects.setVariable: projects.varName"]') as HTMLInputElement, 'TOKEN');
    await act(async () => button(container, 'projects.setVariable')!.click());
    expect(toaster.show).toHaveBeenCalledWith({
      message: 'projects.varError: TOKEN — секрет проекта: его задаёт админ',
      intent: 'danger',
    });
    act(() => root.unmount());
  });
});
