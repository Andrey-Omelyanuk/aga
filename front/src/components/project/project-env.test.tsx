import { describe, expect, it, vi, beforeEach } from 'vitest';

vi.mock('@/services/http', () => ({
  default: { get: vi.fn(), put: vi.fn(), delete: vi.fn() },
  API_BASE: 'http://api.test',
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

import http from '@/services/http';
import { toaster } from '@/utils/toaster';
import { ProjectEnv } from './ProjectEnv';
import { button, field, press, renderLoaded, type } from '@/test/render';

const at = '2026-12-20T10:00:00Z';
let vars: unknown[];
let stations: unknown[];

const render = (canSetVariables: boolean, canSetSecrets: boolean) =>
  renderLoaded(<ProjectEnv projectId={1} canSetVariables={canSetVariables} canSetSecrets={canSetSecrets} />);

const row = (name: string) => document.querySelector<HTMLElement>(`[data-testid="project-var-${name}"]`)!;
describe('ProjectEnv', () => {
  beforeEach(() => {
    vi.resetAllMocks();
    vars = [
      { name: 'API_URL', value: 'https://api', is_secret: false, updated_by: 'alice', updated_at: at },
      { name: 'DB_PASSWORD', value: null, is_secret: true, updated_by: 'bob', updated_at: at },
    ];
    stations = [];
    vi.mocked(http.get).mockImplementation(async (url: string) => ({
      data: url.endsWith('/env-stations') ? stations : vars,
    }));
    vi.mocked(http.put).mockResolvedValue({ data: { notice: 'sent' } });
    vi.mocked(http.delete).mockResolvedValue({ data: { notice: 'sent' } });
  });

  it('участник видит переменные и авторов правок, у секрета — только имя, правки нет', async () => {
    const { container } = await render(false, false);
    expect(row('API_URL').textContent).toContain('https://api');
    expect(row('API_URL').textContent).toContain('@alice');
    expect(row('DB_PASSWORD').textContent).toContain('projects.secret');
    expect(container.querySelector('input, textarea, button')).toBeNull();
  });

  it('значение секрета админ видит только по кнопке «Показать»', async () => {
    vars = [{ name: 'TOKEN', value: 's3cr3t', is_secret: true, updated_by: 'bob', updated_at: at }];
    await render(true, true);
    expect(row('TOKEN').textContent).not.toContain('s3cr3t');
    await press(row('TOKEN'), 'projects.showValue');
    expect(row('TOKEN').textContent).toContain('s3cr3t');
    await press(row('TOKEN'), 'projects.hideValue');
    expect(row('TOKEN').textContent).not.toContain('s3cr3t');
  });

  it('член команды задаёт, меняет и удаляет переменную, но не секрет', async () => {
    const { container } = await render(true, false);
    expect(button(container, 'projects.setSecret')).toBeUndefined();
    expect(row('DB_PASSWORD').querySelector('button')).toBeNull();

    type(field(document, 'projects.setVariable: projects.varName'), 'PEM');
    type(field<HTMLTextAreaElement>(document, 'projects.setVariable: projects.varValue'), 'a\nb');
    await press(container, 'projects.setVariable');
    expect(http.put).toHaveBeenCalledWith('/projects/1/env/PEM', { value: 'a\nb' });

    await press(row('API_URL'), 'projects.changeValue');
    const value = field<HTMLTextAreaElement>(document, 'API_URL: projects.varValue');
    expect(value.value).toBe('https://api');
    type(value, 'https://api2');
    await press(row('API_URL'), 'common.save');
    expect(http.put).toHaveBeenCalledWith('/projects/1/env/API_URL', { value: 'https://api2' });

    await press(row('API_URL'), 'common.delete');
    expect(http.delete).not.toHaveBeenCalled();
    await press(document, 'common.delete');
    expect(http.delete).toHaveBeenCalledWith('/projects/1/env/API_URL');
  });

  it('админ задаёт секрет; при замене прежнее значение на экран не выводится', async () => {
    vars = [{ name: 'TOKEN', value: 'old', is_secret: true, updated_by: 'bob', updated_at: at }];
    const { container } = await render(true, true);
    type(field(document, 'projects.setSecret: projects.varName'), 'KEY');
    type(field<HTMLTextAreaElement>(document, 'projects.setSecret: projects.varValue'), 's3cr3t');
    await press(container, 'projects.setSecret');
    expect(http.put).toHaveBeenCalledWith('/projects/1/secrets/KEY', { value: 's3cr3t' });
    await press(row('TOKEN'), 'projects.changeValue');
    expect(field<HTMLTextAreaElement>(document, 'TOKEN: projects.varValue').value).toBe('');
  });

  it('причину отказа видно, введённое остаётся', async () => {
    vi.mocked(http.put).mockRejectedValue({ response: { status: 409, data: 'TOKEN — секрет проекта' } });
    const { container } = await render(true, false);
    const name = field(document, 'projects.setVariable: projects.varName');
    type(name, 'TOKEN');
    await press(container, 'projects.setVariable');
    expect(toaster.show).toHaveBeenCalledWith({
      message: 'projects.varError: TOKEN — секрет проекта',
      intent: 'danger',
    });
    expect(name.value).toBe('TOKEN');
  });

  it.each([
    ['no_chat', 'projects.noticeNoChat'],
    ['no_agent', 'projects.noticeNoAgent'],
  ])('агент-админ об изменении не узнает (%s) — страница предупреждает', async (notice, text) => {
    vi.mocked(http.put).mockResolvedValue({ data: { notice } });
    const { container } = await render(true, false);
    expect(container.querySelector('[role="status"]')).toBeNull();
    type(field(document, 'projects.setVariable: projects.varName'), 'MODE');
    await press(container, 'projects.setVariable');
    expect(container.querySelector('[role="status"]')!.textContent).toBe(text);
  });

  it('админ видит, на каких станциях значение прежнее, чужое или уже удалено из проекта', async () => {
    stations = [
      { workstation_id: 1, vars: [{ name: 'API_URL', state: 'stale' }, { name: 'GONE', state: 'deleted' }] },
      { workstation_id: 2, vars: [{ name: 'API_URL', state: 'other_project' }] },
    ];
    const { container } = await render(true, true);
    expect(row('API_URL').textContent).toContain('space-1: projects.onStation.stale');
    expect(row('API_URL').textContent).toContain('space-2: projects.onStation.otherProject');
    expect(container.textContent).toContain('space-1: GONE');
  });

  it('сбой загрузки не выдаётся за «переменных нет»; можно повторить', async () => {
    vi.mocked(http.get).mockRejectedValueOnce(new Error('boom'));
    const { container } = await render(false, false);
    expect(container.textContent).toContain('projects.envLoadError');
    expect(container.textContent).not.toContain('projects.envEmpty');
    await press(container, 'projects.retry');
    expect(row('API_URL').textContent).toContain('https://api');
  });
});
