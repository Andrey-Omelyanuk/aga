import { act, useState } from 'react';
import { expect, it } from 'vitest';
import { render } from '@/test/render';
import { useLoad } from './useLoad';

/** Запросы по ключу, ответ на каждый даёт тест. */
function setup(keep: boolean) {
  const requests: Record<string, { resolve: (v: string) => void; reject: () => void }> = {};
  let open = (_key: string) => {};
  const Probe = ({ id }: { id: string }) => {
    const load = () => new Promise<string>((resolve, reject) => (requests[id] = { resolve, reject }));
    const { data, failed } = useLoad(load, [id], { keep });
    return <>{failed ? 'ошибка' : (data ?? 'загрузка')}</>;
  };
  const Host = () => {
    const [id, setId] = useState('a');
    open = setId;
    return <Probe id={id} />;
  };
  const { container } = render(<Host />);
  return {
    text: () => container.textContent,
    open: (id: string) => act(() => open(id)),
    answer: (id: string, value: string) => act(async () => requests[id].resolve(value)),
    fail: (id: string) => act(async () => requests[id].reject()),
  };
}

it('ответ устаревшего запроса не показывается', async () => {
  const page = setup(false);
  page.open('b');
  await page.answer('b', 'данные b');
  await page.answer('a', 'данные a');
  expect(page.text()).toBe('данные b');
});

it('при частых reload показан каждый свежий ответ, а более старый — нет', async () => {
  const answers: ((v: string) => void)[] = [];
  const load = () => new Promise<string>((resolve) => answers.push(resolve));
  let reload = async () => {};
  const Probe = () => {
    const loaded = useLoad(load, []);
    reload = loaded.reload;
    return <>{loaded.data ?? 'загрузка'}</>;
  };
  const { container } = render(<Probe />);
  const answer = (n: number) => act(async () => answers[n](`ответ ${n}`));
  act(() => {
    void reload();
    void reload();
  });
  await answer(0);
  expect(container.textContent).toBe('ответ 0');
  await answer(2);
  await answer(1);
  expect(container.textContent).toBe('ответ 2');
});

it('при смене deps прежние данные убираются, с keep — остаются до ответа', async () => {
  for (const keep of [false, true]) {
    const page = setup(keep);
    await page.answer('a', 'данные a');
    page.open('b');
    expect(page.text()).toBe(keep ? 'данные a' : 'загрузка');
    await page.fail('b');
    expect(page.text()).toBe('ошибка');
  }
});
