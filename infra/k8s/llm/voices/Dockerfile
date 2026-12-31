# Локальные голоса (server.py). Модели — в образе: под стартует без сети.
FROM python:3.12-slim

RUN pip install --no-cache-dir torch==2.9.1 --index-url https://download.pytorch.org/whl/cpu
RUN pip install --no-cache-dir numpy==2.6.0 num2words==0.5.14 onnxruntime==1.32.0 \
    silero-stress==1.5 soundfile==0.14.0 supertonic==1.3.1

# Модель Silero — код вместе с весами, поэтому только эти файлы.
ADD https://models.silero.ai/models/tts/ru/v5_6_ru.pt \
    https://models.silero.ai/models/tts/ru/v5_cis_base.pt /models/
RUN cd /models && chmod 644 *.pt && printf '%s\n' \
    "04cc9b1d08ce38bcaa9d02c488d80d3e6806d17f7eaa7c95982f36a3cbf50b2e  v5_6_ru.pt" \
    "ba41b18f6a707ad93605a162998865e7c087153d2e010a26dd02229dab0e672a  v5_cis_base.pt" | sha256sum -c

RUN useradd -m voices
USER voices
WORKDIR /app
# Версия весов прибита к версии пакета.
RUN python -c "from supertonic import TTS; TTS(auto_download=True)"

COPY words.py server.py ./
CMD ["python", "server.py"]
