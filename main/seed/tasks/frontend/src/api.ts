export interface Task {
  id: number;
  title: string;
  done: boolean;
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const response = await fetch(path, {
    method,
    headers: body === undefined ? undefined : { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!response.ok) {
    const failure = await response.json().catch(() => null);
    throw new Error(failure?.error ?? `Сервер ответил ${response.status}`);
  }
  return (response.status === 204 ? undefined : await response.json()) as T;
}

export const listTasks = () => request<Task[]>('GET', '/api/tasks');
export const createTask = (task: Pick<Task, 'title'>) => request<Task>('POST', '/api/tasks', task);
export const updateTask = (id: number, change: Partial<Omit<Task, 'id'>>) =>
  request<Task>('PATCH', `/api/tasks/${id}`, change);
export const deleteTask = (id: number) => request<void>('DELETE', `/api/tasks/${id}`);
