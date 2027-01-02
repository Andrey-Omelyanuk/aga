import { Model, model, field, id, BOOLEAN, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';

/** Подключение к LLM: название, url API, ключ доступа и модель (model_name —
 *  «model» зарезервировано базовым классом mobx-модели). Агент набора ссылается
 *  на подключение (llm_id); одно подключение — дефолтное (is_default): к нему
 *  ходят агенты без своего подключения; одно может расшифровывать голос
 *  (is_speech) и одно — озвучивать ответы (narrator_voice — каким голосом). Ключ наружу не отдаётся — только признак
 *  has_api_key и админу края ключа (api_key_hint); задать/заменить ключ может админ (write-only поле в API).
 *  Дефолтной LLM из env нет. native_tools — режим инструментов агента:
 *  нативный function calling (true) или запасной текстовый — блоки ```bash. */
@api('llms')
@model
export class Llm extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) name!: string;
  @field(STRING()) api_url!: string;
  @field(BOOLEAN()) has_api_key!: boolean;
  /** Края ключа (`sk-proj-9f3c…a1b2`); участнику и у короткого ключа — null. */
  @field() api_key_hint: string | null = null;
  @field(STRING()) model_name!: string;
  @field(BOOLEAN()) is_default!: boolean;
  @field(BOOLEAN()) is_speech!: boolean;
  @field() narrator_voice: string | null = null;
  @field(BOOLEAN()) native_tools!: boolean;
  /** Предел токенов ответа и температура; null — дефолт ядра. */
  @field() max_tokens: number | null = null;
  @field() temperature: number | null = null;
}