import { expect, it, vi } from 'vitest';
import preferences from '@/services/preferences';
import { lastProject, type Project } from './Project';

vi.mock('@/services/http', () => ({ default: {}, API_BASE: 'http://api.test' }));

const projects = [
  { id: 1, is_settings: true },
  { id: 2, is_settings: false },
  { id: 3, is_settings: false },
] as Project[];

it.each([
  ['открытый последним', 3, 3],
  ['проект настроек, если админ был в нём', 1, 1],
  ['первый, если последнего больше нет', 9, 2],
  ['первый, если человек здесь впервые', undefined, 2],
])('человек продолжает с проекта: %s', (_, saved, expected) => {
  preferences.load(saved === undefined ? {} : { project: saved });
  expect(lastProject(projects)?.id).toBe(expected);
});
