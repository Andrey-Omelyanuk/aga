import http from '@/services/http';

/** Планы проектов. Ведут их агенты по просьбе в чате; человек может только
 *  отменить, поэтому создания и правок здесь нет. */

export type PlanState = 'open' | 'done' | 'cancelled';

export interface PlanItem {
  id: number;
  text: string;
  done: boolean;
  /** Кто из людей попросил и когда: просьбу, переданную ботами, ядро ведёт до
   *  человека. */
  asked_by_name: string;
  asked_at: string;
  /** Чат, откуда пункт (у нити — чат, где она начата); null — чат удалён. */
  chat_id: number | null;
  message_id: number;
}

export interface Plan {
  id: number;
  project_id: number;
  title: string;
  state: PlanState;
  created_at: string;
  closed_at: string | null;
  /** Кто отменил план кнопкой; null — открыт или закрыт агентом. */
  cancelled_by: string | null;
  items: PlanItem[];
  /** Может ли текущий пользователь отменить план. */
  can_cancel: boolean;
}

export interface PlanEntry {
  id: number;
  action:
    | 'created'
    | 'item_added'
    | 'item_changed'
    | 'item_removed'
    | 'item_done'
    | 'item_undone'
    | 'done'
    | 'cancelled'
    | 'reopened';
  /** Текст пункта или название плана. */
  detail: string;
  actor_name: string;
  /** Кто попросил агента; null — человек сделал это сам, кнопкой. */
  asked_by_name: string | null;
  chat_id: number | null;
  chat_title: string | null;
  message_id: number | null;
  created_at: string;
}

/** Какие планы показать; поля нет — любые. */
export interface PlanFilter {
  project?: number;
  state?: PlanState;
  /** Чат, где план создали или дополняли. */
  chat?: number;
}

export const planApi = {
  /** Открытые первыми. */
  list: async (filter: PlanFilter) => (await http.get<Plan[]>('/plans', { params: filter })).data,
  /** Последние правки — первыми. */
  history: async (id: number) => (await http.get<PlanEntry[]>(`/plans/${id}/history`)).data,
  cancel: (id: number) => http.post(`/plans/${id}/cancel`, {}),
};
