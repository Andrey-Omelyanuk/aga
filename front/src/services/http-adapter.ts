import { Adapter, Filter, Model, Query, RequestConfig, ID } from 'mobx-model-ui';

import http from './http';

const upload = (config?: RequestConfig) => ({ onUploadProgress: config?.onUploadProgress as any });
const abortable = (config?: RequestConfig) => ({ signal: config?.controller?.signal });

export class HttpAdapter<M extends Model> extends Adapter<M> {
  readonly endpoint: string;

  constructor(endpoint = '') {
    super();
    // Без trailing slash: ядро (Axum) матчит маршруты точно (/projects,
    // /projects/:id, /chats/:id/messages), в отличие от Django-эталона.
    this.endpoint = endpoint;
  }

  private url(...parts: Array<ID | string>): string {
    return [this.endpoint, ...parts].join('/');
  }

  async create(rawData: any, config?: RequestConfig): Promise<any> {
    return (await http.post(this.url(), rawData, upload(config))).data;
  }

  async update(id: ID, onlyChangedRawData: any, config?: RequestConfig): Promise<any> {
    return (await http.patch(this.url(id), onlyChangedRawData, upload(config))).data;
  }

  async delete(id: ID): Promise<void> {
    await http.delete(this.url(id));
  }

  async action(id: ID, name: string, kwargs: Record<string, any>, config?: RequestConfig): Promise<any> {
    return (await http.post(this.url(id, name), kwargs, upload(config))).data;
  }

  async modelAction(name: string, kwargs: Record<string, any>, config?: RequestConfig): Promise<any> {
    return (await http.post(this.url(name), kwargs, upload(config))).data;
  }

  async get(id: ID, config?: RequestConfig): Promise<any> {
    return (await http.get(this.url(id), abortable(config))).data;
  }

  async load(query: Query<M>, config?: RequestConfig): Promise<any[]> {
    return (await http.get(`${this.url()}?${this.getURLSearchParams(query)}`, abortable(config))).data;
  }

  async find(query: Query<M>, config?: RequestConfig): Promise<any> {
    return this.load(query, config);
  }

  // Подсчёта и уникальных значений в API ядра нет: страниц по номерам
  // (QueryPage) и списков значений (QueryDistinct) клиент не использует.
  getTotalCount(_filter: Filter): Promise<number> {
    throw new Error('getTotalCount: API ядра не считает записи');
  }

  getDistinct(_filter: Filter, _field: string): Promise<any[]> {
    throw new Error('getDistinct: API ядра не отдаёт уникальные значения');
  }

  getURLSearchParams(query: Query<M>): URLSearchParams {
    const searchParams = query.filter ? query.filter.URLSearchParams : new URLSearchParams();
    if (query.orderBy.value.length) searchParams.set('__order_by', query.orderBy.toString());
    if (query.limit.value !== undefined) searchParams.set('__limit', query.limit.toString());
    if (query.offset.value !== undefined) searchParams.set('__offset', query.offset.toString());
    if (query.relations.value.length) searchParams.set('__relations', query.relations.toString());
    if (query.fields.value.length) searchParams.set('__fields', query.fields.toString());
    if (query.omit.value.length) searchParams.set('__omit', query.omit.toString());
    return searchParams;
  }
}

// Декоратор модели: назначает REST-репозиторий по endpoint.
export function api(endpoint: string) {
  return (cls: any) => {
    cls.defaultRepository.adapter = new HttpAdapter(endpoint);
  };
}
