import { useLocation, useNavigate, useParams } from 'react-router-dom';

/** Выбранная запись раздела живёт в адресе (`<раздел>/:id`): ссылку можно
 *  отдать, а «назад» на телефоне возвращает к списку. */
export function useSelectedId(section: string): [number | null, (id: number | null) => void] {
  const { id } = useParams();
  const { search } = useLocation();
  const navigate = useNavigate();
  const select = (next: number | null) =>
    navigate({ pathname: next === null ? section : `${section}/${next}`, search });
  return [id ? Number(id) : null, select];
}
