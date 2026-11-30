FROM python:3.12-slim

RUN apt-get update
RUN apt-get install texlive-fonts-recommended -y
RUN apt-get install texlive-lang-cyrillic -y
RUN apt-get install texlive-latex-extra -y
RUN apt clean && rm -rf /var/lib/apt/lists/*

ENV APP_HOME=/usr/src/app

RUN mkdir -p ${APP_HOME}
WORKDIR ${APP_HOME}

COPY requirements.txt .

RUN python3 -m pip install --upgrade pip
RUN pip3 install --no-cache-dir -r requirements.txt

COPY app.py .

CMD ["python3", "app.py"]
