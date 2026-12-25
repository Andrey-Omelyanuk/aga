import { useEffect, useState, type FormEvent } from 'react';
import { createTask, deleteTask, listTasks, updateTask, type Task } from './api';

export function App() {
  const [tasks, setTasks] = useState<Task[] | null>(null);
  const [title, setTitle] = useState('');
  const [error, setError] = useState('');

  /** Выполнить запрос и перечитать список; отказ — показать. */
  async function run(action: () => Promise<unknown>) {
    try {
      await action();
      setTasks(await listTasks());
      setError('');
      return true;
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      return false;
    }
  }

  useEffect(() => {
    void run(async () => {});
  }, []);

  async function add(event: FormEvent) {
    event.preventDefault();
    if (await run(() => createTask({ title }))) setTitle('');
  }

  return (
    <main>
      <h1>Список задач</h1>
      <form onSubmit={add}>
        <input aria-label="Новая задача" value={title} onChange={(e) => setTitle(e.target.value)} />
        <button disabled={!title.trim()}>Добавить</button>
      </form>
      {error && <p role="alert">{error}</p>}
      {!tasks && !error && <p>Загрузка…</p>}
      {tasks?.length === 0 && <p>Задач нет</p>}
      <ul>
        {tasks?.map((task) => (
          <li key={task.id}>
            <label>
              <input
                type="checkbox"
                checked={task.done}
                onChange={() => run(() => updateTask(task.id, { done: !task.done }))}
              />
              <span className={task.done ? 'done' : undefined}>{task.title}</span>
            </label>
            <button aria-label={`Удалить: ${task.title}`} onClick={() => run(() => deleteTask(task.id))}>
              ×
            </button>
          </li>
        ))}
      </ul>
    </main>
  );
}
