<div align="center">

<img src="https://raw.githubusercontent.com/elfenomenokim/yhfolio/main/docs/logo.svg" width="96" height="96" alt="대조를 마친 두 거래 내역">

# yhfolio

**주식 포트폴리오, 이제 AI한테 맡기세요.**

"오늘 내 계좌 전부 얼마 벌었어?" "이 체결 캡처 넣어 줘." Claude나 Codex에게 말하면 yhfolio가 야후 파이낸스 포트폴리오를 읽고 적습니다. 증권사 계좌는 연결하지 않고, AI 없이 직접 써도 됩니다.

[English](https://github.com/elfenomenokim/yhfolio/blob/main/README.md) · 윈도우와 맥 · [처음 써 보기](#처음-써-보기) · [AI에게 맡기기](#ai에게-맡기기) · [명령어](#명령어로-쓰기)

[![PyPI](https://img.shields.io/pypi/v/yhfolio?color=06765b)](https://pypi.org/project/yhfolio/) [![crates.io](https://img.shields.io/crates/v/yhfolio?color=06765b)](https://crates.io/crates/yhfolio) [![MIT](https://img.shields.io/badge/license-MIT-06765b)](https://github.com/elfenomenokim/yhfolio/blob/main/LICENSE)

</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/yhfolio/main/docs/demo/dark-ko.gif">
    <img src="https://raw.githubusercontent.com/elfenomenokim/yhfolio/main/docs/demo/light-ko.gif" width="840" alt="예시 화면: 기존 포트폴리오에서 삼성전자 1주를 6만 원에 산 내역을 입력하고 저장 결과를 확인합니다.">
  </picture>
</p>

## AI에게 맡기기

한 번 연결해 두면 이렇게 말하면 됩니다.

> 내 계좌 전부 오늘 얼마 벌었어?

> (증권사 체결 화면을 캡처해 붙이고) 이거 야후 포트폴리오에 넣어 줘.

평가액, 오늘 손익, 비중과 지난 배당은 야후가 계산한 값입니다. 증권사가 여러 곳이면 야후에 계좌별로 포트폴리오를 만들어 한 번에 보세요.

AI가 화면에서 읽은 거래를 yhfolio로 미리 보여 줍니다. 야후에 이미 있는 거래는 건너뛰고, **"저장해"라고 답한 뒤에 저장합니다.** 숫자를 잘못 읽을 수 있으니 수량과 단가는 직접 확인하세요.

- **Claude Code:** `claude mcp add yhfolio -- yhfolio mcp --allow-save`
- **Codex:** `codex mcp add yhfolio -- yhfolio mcp --allow-save`
- **Claude 데스크톱 앱:** **설정 → 개발자 → 구성 편집**에서 연 파일에 아래 내용을 넣고 앱을 다시 켜세요. `command`에는 받은 실행 파일의 전체 경로를 적습니다. 윈도우 경로의 `\`는 `\\`로 두 번 씁니다.

  ```json
  {"mcpServers": {"yhfolio": {"command": "C:\\yhfolio\\yhfolio.exe", "args": ["mcp", "--allow-save"]}}}
  ```

`--allow-save`를 빼면 AI는 조회와 미리보기만 합니다. 로그인은 yhfolio가 여는 창에서 직접 하므로 비밀번호는 AI에 전달되지 않습니다. 조회한 포트폴리오와 거래 내역은 쓰는 AI 서비스로 전송됩니다.

## 처음 써 보기

**윈도우에서는 더블 클릭으로 시작합니다.** 명령어를 외울 필요가 없습니다. 야후 계정과 Chrome, Edge, Chromium 중 하나만 준비하세요.

### 1. 파일 열기

[다운로드 페이지](https://github.com/elfenomenokim/yhfolio/releases/latest) 아래에서 **Assets**가 접혀 있으면 눌러 펼치세요. 대부분의 윈도우 PC는 x64입니다. **Source code**가 아니라 `yhfolio-0.3.1-windows-x64.zip`을 받으세요. [파일 확인 방법과 보안 경고 안내](https://github.com/elfenomenokim/yhfolio/blob/main/docs/ko/install.md)

ZIP 파일을 오른쪽 클릭해 **모두 압축 풀기**를 누르세요. 풀린 폴더 안에서 `yhfolio.exe`를 더블 클릭하세요. 이름이 `yhfolio`로만 보이면 유형이 **응용 프로그램**인 파일을 여세요. 질문이 나오면 답을 입력하고 Enter를 누르세요.

**맥이라면 이 두 줄만 다릅니다.**

1. 같은 페이지에서 `yhfolio-0.3.1-macos-universal.tar.gz`를 받아 [확인](https://github.com/elfenomenokim/yhfolio/blob/main/docs/ko/install.md#맥에서-파일-확인하고-열기)한 뒤 압축을 푸세요.
2. 터미널에 `cd`와 공백을 입력하고 풀린 폴더를 끌어다 놓은 뒤 Enter를 누르세요. `./yhfolio`를 입력하고 Enter를 누르세요.

### 2. 야후에 로그인하기

**yhfolio는 비밀번호가 아니라 로그인 쿠키를 이 PC에 암호화하지 않고 저장합니다.** 공용 PC에서는 쓰지 마세요. 지우려면 프로그램과 로그인 창을 닫고 파일 탐색기 주소 표시줄에 `%USERPROFILE%\.local\state`를 붙여 넣은 뒤 Enter를 누르세요. 그 안의 **`yhfolio` 폴더만** 지우면 됩니다. 야후의 매매 기록은 남습니다. [맥과 다른 경로](https://github.com/elfenomenokim/yhfolio/blob/main/docs/ko/install.md#로그인-정보-지우기)

`지금 로그인할까요?`에 **예**라고 답하세요. 평소 브라우저에 로그인해 있어도 새로 열린 전용 창에서 다시 로그인합니다. **로그인 상태 유지**를 켜고 로그인을 마친 뒤, 처음 질문이 나온 yhfolio 창으로 돌아오세요.

**야후에 포트폴리오가 있으면 바로 메뉴가 나옵니다.** 새로 만들지 말고 쓰던 포트폴리오를 선택하세요. 하나도 없을 때만 이름과 통화(원화는 `KRW`)를 묻습니다. 매매에 따라 잔액이 바뀌게 할지 정하세요. 야후에 표시되는 잔액만 달라집니다. `야후에 만들까요?`에 **예**라고 답하면 메뉴가 나옵니다.

### 3. 지난 매매 한 건 입력하기

예를 들어 2026년 12월 15일에 삼성전자 1주를 6만 원에 샀다고 해 볼게요. **실제로 저장할 때는 본인 체결 내역으로 바꾸세요.** 도중에 그만두려면 `/cancel`을 입력하세요.

1. `메뉴 번호 [0]`에 **1**을 입력하세요. **1. 거래 기록하기**입니다.
2. 포트폴리오가 여러 개면 `포트폴리오 번호 또는 이름`에 **쓰던 포트폴리오의 번호**를 입력하세요. 영상에서는 원화 포트폴리오가 **2번**입니다. 하나뿐이면 이 질문은 건너뜁니다.
3. `매수 / 매도 [매수]` → **매수**
4. `야후 종목 코드 (예: AAPL, 005930.KS)` → **005930**
5. `005930에 맞는 종목을 고르세요.` 아래에 `1. 005930.KS  Samsung Electronics`가 보이면 **1**을 입력하세요.
6. `수량 (예: 0.5)` → **1** (1주)
7. `단가 (KRW)` → **60,000** (한 주 가격)
8. `거래일, 거래소 현지 날짜 (예: 2026-12-15)` → **2026-12-15**. 대괄호에 다른 날짜가 보여도 체결일을 직접 적으세요.
9. `거래를 한 건 더 입력할까요?` → **아무것도 입력하지 말고 Enter**를 누르세요.

같은 내역이 이미 있으면 하나 더 기록할지 묻습니다. 별개의 체결이 아니라면 Enter로 건너뛰세요.

### 4. 저장하고 야후에서 확인하기

포트폴리오 이름이 맞는지 먼저 보고, `미리보기:` 아래에서 날짜, 종목, 수량과 단가를 확인하세요. 예시에서는 이렇게 나옵니다.

> 2026-12-15 (화)  005930.KS (Samsung Electronics) 1주를 60,000 KRW에 매수

잘못 적었다면 `야후에 저장할까요?`에서 Enter만 누르세요. 저장하지 않고 메뉴로 돌아갑니다. **1번**을 골라 다시 입력하세요.

맞으면 **예**라고 답하세요. **증권사 주문은 나가지 않습니다.** `야후에 1건을 저장했습니다.`라는 문구가 나올 때까지 창을 열어 두세요. 저장한 뒤에도 메뉴 **2번**에서 한 건씩 고칠 수 있습니다.

[야후 파이낸스](https://finance.yahoo.com/portfolios/)에서 **My Portfolio → 방금 고른 포트폴리오 → Holdings**로 가세요. **005930.KS** 옆 화살표를 펼치고 **Transactions**에서 매수 내역을 확인하세요.

## 먼저 해 볼 세 가지

- 매매가 여러 건이면 [CSV 가져오기](https://github.com/elfenomenokim/yhfolio/blob/main/docs/ko/commands.md#csv-가져오기) 명령으로 한꺼번에 미리 보세요.
- **2. 최근 내역 확인·수정·삭제**에서 번호를 골라 잘못 적은 단가나 날짜를 고치세요.
- **3. 증권사와 대조**에서 증권사에 표시된 수량과 현금을 입력해 야후와 비교하세요.

## 다른 점

- **기존 기록을 그대로 둡니다.** 파일에는 같은 체결이 두 건인데 야후에는 한 건만 있다면 한 건만 추가합니다.
- **한글 거래 내역도 읽습니다.** 파일이 없으면 메뉴에서 직접 입력하세요. CSV가 있으면 ‘체결일’, ‘매수’처럼 증권사가 쓰는 말에 맞출 수 있습니다.
- **자정이 넘어도 미국장 날짜를 씁니다.** 한국에서 30일 새벽에 애플을 샀어도 뉴욕이 29일 장중이면 29일을 제안합니다.
- **저장하면 야후에 실제로 기록된 거래와 잔액을 보여 줍니다.** 3번 메뉴에서 증권사의 보유 수량과 현금을 대조하세요.

## 명령어로 쓰기

**더블 클릭으로 쓴다면 이 부분은 건너뛰세요.** 터미널에서 쓰려면 [실행 경로(PATH) 등록](https://github.com/elfenomenokim/yhfolio/blob/main/docs/ko/install.md#선택-사항-명령어로-쓰기)이나 [uv 또는 Cargo로 한 줄 설치](https://github.com/elfenomenokim/yhfolio/blob/main/docs/ko/install.md#한-줄-설치)를 참고하세요.

로그인한 뒤 아래 명령을 한 줄씩 실행하면 버전과 목록을 확인하고, 애플과 삼성전자 매수를 각각 미리 봅니다. 저장하지 않습니다.

`yhfolio --version`<br>
`yhfolio list`<br>
`yhfolio buy AAPL 2 225.50 --portfolio 1`<br>
`yhfolio buy 005930.KS 1 60,000 --portfolio 1`

`list`의 첫 줄이 1번입니다. `--portfolio 1`의 숫자를 내 포트폴리오 번호로 바꾸세요. 포트폴리오가 하나뿐이면 `--portfolio 1`을 빼도 됩니다.

`yhfolio risk --drop 10`으로 계좌의 베타와 시장이 10% 하락했을 때의 계산값을 확인할 수 있습니다. `yhfolio rebalance p_41 --target FERN=20`은 목표 비중 20%를 맞추려면 몇 주를 사고팔아야 하는지 보여 줍니다(가상 계좌·종목 예시). 두 명령 모두 야후에 기록하거나 주문을 내지 않습니다. [위험과 목표 수량 명령](docs/ko/commands.md#포트폴리오-위험과-목표-수량) · [지수와 수익률 비교](docs/ko/commands.md#실제-수익률) · [해외 상장 주식 양도소득세 추정](docs/ko/commands.md#한국-양도소득세-추정)

펀드 정보에 따라 계좌 베타가 크게 달라질 때만 확인을 요청합니다. 이번 계산에만 답을 적용할 수도 있고, 다음에도 쓰도록 로컬에 저장할 수도 있습니다.

## 사용 전 확인할 점

- 증권사에 주문을 내지 않습니다. 미리보기 때 야후에 조회하며 저장하면 거래와 메모가 야후에 전송됩니다.
- 야후가 접속 방식을 바꾸면 작동하지 않을 수 있습니다. 접속이 거절되면 안내한 시간만큼 기다리세요.
- 저장 도중 끊기면 야후에서 먼저 확인하세요. 저장됐는지 확인이 안 돼도 프로그램이 같은 거래를 다시 보내지는 않습니다. 한꺼번에 되돌릴 수 없습니다.
- 한 줄 명령과 파일은 `--apply`를 붙여야 저장합니다. 같은 거래를 한 건 더 넣는 `--again`은 재시도할 때 쓰지 마세요.

## 더 보기

[설치와 로그인](https://github.com/elfenomenokim/yhfolio/blob/main/docs/ko/install.md) · [CSV 가져오기](https://github.com/elfenomenokim/yhfolio/blob/main/docs/ko/commands.md#csv-가져오기) · [현금과 배당세](https://github.com/elfenomenokim/yhfolio/blob/main/docs/ko/commands.md#증권사와-대조하기) · [명령어와 Rust 라이브러리](https://github.com/elfenomenokim/yhfolio/blob/main/docs/ko/commands.md) · [개발 참여](https://github.com/elfenomenokim/yhfolio/blob/main/CONTRIBUTING.md)

도움이 됐다면 다른 투자자도 찾기 쉽도록 [별표](https://github.com/elfenomenokim/yhfolio)를 눌러 주세요. 개인정보를 뺀 예시로 [문제를 알려 주세요](https://github.com/elfenomenokim/yhfolio/issues). [보안 문제는 비공개로 신고하세요](https://github.com/elfenomenokim/yhfolio/blob/main/SECURITY.md).

[MIT 라이선스](https://github.com/elfenomenokim/yhfolio/blob/main/LICENSE) · 야후와 제휴하지 않은 독립 프로젝트입니다.
