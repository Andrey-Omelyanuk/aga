import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { App } from './App';
import * as api from './api';

vi.mock('./api');

beforeEach(() => vi.mocked(api.listTasks).mockResolvedValue([]));
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

test('пустой список — «Задач нет»', async () => {
  render(<App />);
  expect(await screen.findByText('Задач нет')).toBeTruthy();
});

test('новая задача уходит на сервер, поле очищается', async () => {
  render(<App />);
  await screen.findByText('Задач нет');
  const milk = { id: 1, title: 'Молоко', done: false };
  vi.mocked(api.createTask).mockResolvedValue(milk);
  vi.mocked(api.listTasks).mockResolvedValue([milk]);

  const input = screen.getByLabelText<HTMLInputElement>('Новая задача');
  fireEvent.change(input, { target: { value: 'Молоко' } });
  fireEvent.click(screen.getByText('Добавить'));

  expect(await screen.findByText('Молоко')).toBeTruthy();
  expect(api.createTask).toHaveBeenCalledWith({ title: 'Молоко' });
  expect(input.value).toBe('');
});

test('отказ сервера виден', async () => {
  vi.mocked(api.listTasks).mockRejectedValue(new Error('внутренняя ошибка'));
  render(<App />);
  expect((await screen.findByRole('alert')).textContent).toBe('внутренняя ошибка');
});
