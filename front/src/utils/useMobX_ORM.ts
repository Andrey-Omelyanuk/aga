import { useEffect } from 'react';
import { config } from 'mobx-model-ui';
import { useLocation, useNavigate, useSearchParams } from 'react-router-dom';

// Синхронизация mobx-model-ui (Variable/Input с syncURL) с URL-строкой.
// Вызывается один раз в корневом layout — до создания любых syncURL-входов.

const url_changed_callbacks = new Set<(params: URLSearchParams) => void>();

const useMobX_ORM = () => {
  const [searchParams] = useSearchParams();
  const location = useLocation();
  const navigate = useNavigate();

  // Параметры пишем в адрес, открытый сейчас (window.location), а не в адрес
  // последней отрисовки layout: ответ запроса (autoReset активного проекта)
  // может прийти между кликом по ссылке и перерисовкой — относительный
  // `?project=` от старого адреса вернул бы пользователя на прошлую страницу.
  // Якорь остаётся: `#msg-7` — сообщение, на котором открыть чат.
  config.UPDATE_SEARCH_PARAMS = (search_params: URLSearchParams) => {
    if (search_params.toString() === new URLSearchParams(window.location.search).toString()) return;
    const { pathname, hash } = window.location;
    navigate({ pathname, search: `?${search_params.toString()}`, hash });
  };
  config.WATCH_URL_CHANGES = (callback: (params: URLSearchParams) => void) => {
    url_changed_callbacks.add(callback);
    return () => {
      url_changed_callbacks.delete(callback);
    };
  };

  useEffect(() => {
    url_changed_callbacks.forEach((callback) => callback(searchParams));
  }, [location]);
};

export default useMobX_ORM;