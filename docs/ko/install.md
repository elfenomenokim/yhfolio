# 설치와 로그인

[처음 써 보기](../../README.ko.md#처음-써-보기) · [명령어](commands.md) · [English](../install.md)

**윈도우에서는 압축을 푼 뒤 `yhfolio.exe`를 더블 클릭하면 됩니다.** 폴더를 옮기거나 실행 경로(PATH)를 바꿀 필요가 없습니다. 로그인에는 야후 계정과 Chrome, Edge, Chromium 중 하나가 필요합니다.

## 윈도우에서 파일 확인하고 열기

대부분의 윈도우 PC는 x64입니다. **설정 → 시스템 → 정보 → 시스템 종류**에 ‘x64 기반 프로세서’가 있는지 확인하세요. ARM 기반 PC는 확인하지 않았습니다.

1. [다운로드 페이지](https://github.com/elfenomenokim/yhfolio/releases/latest) 아래 **Assets**를 펼치세요. `yhfolio-0.1.0-windows-x64.zip`과 `SHA256SUMS.txt`를 같은 폴더에 받으세요. **Source code**는 실행 파일이 아닙니다.
2. 파일 탐색기에서 두 파일이 있는 폴더를 여세요. 위쪽 주소 표시줄을 클릭하고 `powershell`을 입력한 뒤 Enter를 누르세요. 열린 창에 아래 한 줄을 붙여 넣고 Enter를 누르세요.

   ```powershell
   $f = 'yhfolio-0.1.0-windows-x64.zip'; if ((Get-Content .\SHA256SUMS.txt) -contains "$((Get-FileHash $f -Algorithm SHA256).Hash)  $f") { '같음' } else { '다름' }
   ```

3. `같음`은 받은 파일이 다운로드 페이지에 올라온 파일과 일치한다는 뜻입니다. 안전을 보장하지는 않습니다. **`다름`이나 오류가 나오면 실행하지 마세요.**
4. `같음`이 나오면 PowerShell을 닫고 ZIP 파일을 오른쪽 클릭해 **모두 압축 풀기**를 고르세요. 압축을 푼 폴더 안에서 `yhfolio.exe`를 더블 클릭하세요. 확장자가 숨겨져 있으면 이름은 `yhfolio`, 유형은 **응용 프로그램**입니다.

**실행 경고가 뜬다면** 이 실행 파일에는 디지털 서명이 없습니다. SmartScreen에서 **Windows의 PC 보호** 경고가 뜨면, 출처와 해시를 확인했고 실행해도 된다고 판단할 때만 **추가 정보 > 실행**을 누르세요. 악성 소프트웨어라고 나오거나 Smart App Control 또는 회사 정책으로 실행 버튼이 없으면, 보호 기능을 끄지 말고 멈추세요. [Microsoft 안내](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)

## 맥에서 파일 확인하고 열기

1. 애플 실리콘과 인텔 모두 [다운로드 페이지](https://github.com/elfenomenokim/yhfolio/releases/latest)의 **Assets**에서 `yhfolio-0.1.0-macos-universal.tar.gz`와 `SHA256SUMS.txt`를 받으세요. 자동으로 압축이 풀리면 원본 압축 파일도 보관하세요.
2. 터미널에 `cd`와 공백을 입력하고 두 파일이 있는 폴더를 Finder에서 끌어다 놓은 뒤 Enter를 누르세요. 아래 한 줄을 붙여 넣고 Enter를 누르세요.

   ```sh
   shasum -a 256 yhfolio-0.1.0-macos-universal.tar.gz
   ```

3. 앞쪽 64자가 `SHA256SUMS.txt`의 `macos-universal.tar.gz` 줄 앞에 적힌 값과 같은지 확인하세요. **다르면 실행하지 마세요.**
4. 압축을 풀고 터미널에 다시 `cd`와 공백을 입력하세요. 이번에는 실행 파일이 들어 있는 폴더를 끌어다 놓고 Enter를 누른 다음 `./yhfolio`를 실행하세요.

**실행 경고가 뜬다면** Apple 공증을 받지 않은 실행 파일입니다. 개발자를 확인할 수 없다거나 Apple이 악성 소프트웨어 여부를 확인할 수 없다는 경고가 뜨면, 위에서 확인한 파일의 출처를 신뢰할 때만 예외를 허용하세요. 한 번 실행을 시도한 뒤 **시스템 설정 > 개인정보 보호 및 보안**을 열고, 아래쪽 **보안**에서 **그래도 열기**를 누릅니다. 다시 뜨는 창에서 **열기**를 선택하고, 인증을 요구하면 인증합니다. 터미널에서 `./yhfolio`을 다시 실행하세요. 파일이 손상됐거나 Mac에 피해를 줄 수 있다는 경고가 뜨면 열지 마세요. [Apple 안내](https://support.apple.com/ko-kr/102445)

## 로그인 정보 지우기

로그인 쿠키는 비밀번호나 마찬가지입니다. 이 컴퓨터에 암호화하지 않고 보관하므로 쿠키, 내보낸 파일이나 브라우저 데이터를 공유하지 마세요. 평소 브라우저와는 별도라서 처음에는 yhfolio가 연 창에서 직접 로그인해야 합니다.

yhfolio와 전용 로그인 창을 닫은 뒤 아래 폴더에서 **`yhfolio` 폴더만** 지우세요. 모든 프로필의 저장된 로그인과 임시 데이터가 사라집니다. 야후 포트폴리오는 그대로이고 평소 브라우저에서도 로그아웃되지 않습니다.

- **윈도우:** 파일 탐색기 주소 표시줄에 `%USERPROFILE%\.local\state`를 붙여 넣고 Enter를 누르세요. `HOME`을 따로 설정했다면 `%HOME%\.local\state`를 쓰세요.
- **맥:** Finder에서 Shift+Command+G를 누르고 `~/.local/state`를 입력한 뒤 Return을 누르세요.

## 선택 사항: 명령어로 쓰기

폴더를 그대로 쓰려면 그 폴더에서 PowerShell은 `.\yhfolio.exe`, 맥 터미널은 `./yhfolio`를 `yhfolio` 대신 쓰세요. 다른 폴더에서도 `yhfolio`만 입력하려면 아래처럼 실행 경로를 등록하세요.

### 윈도우

1. `yhfolio.exe`가 들어 있는 폴더를 `%LOCALAPPDATA%\Programs\yhfolio`에 둡니다. `Programs` 폴더가 없으면 만드세요.
2. 시작 메뉴에서 **계정의 환경 변수 편집**을 찾습니다. **사용자 변수**의 **Path > 편집 > 새로 만들기**를 누르고 `%LOCALAPPDATA%\Programs\yhfolio`를 추가합니다. 사용자 Path가 없다면 그 값으로 새로 만드세요. **확인**으로 저장한 뒤 새 PowerShell 창을 열어 `yhfolio --version`을 실행합니다.

### 맥

1. `yhfolio` 실행 파일이 들어 있는 폴더를 사용자 홈의 `Applications` 폴더로 옮기고, 폴더 이름을 `yhfolio`로 바꿉니다. 홈에 `Applications` 폴더가 없으면 만드세요.
2. 터미널(기본 zsh)에서 아래 명령을 실행합니다. 첫 줄은 새 터미널에도 경로를 적용하므로 한 번만 실행하세요.

   ```sh
   printf '\nexport PATH="$HOME/Applications/yhfolio:$PATH"\n' >> "$HOME/.zprofile"
   export PATH="$HOME/Applications/yhfolio:$PATH"
   yhfolio --version
   ```

`yhfolio 0.1.0`이 나오면 됩니다. 윈도우에서는 Visual C++ 런타임을 따로 설치할 필요가 없습니다. 리눅스에서의 실행은 확인하지 않았습니다. [소스 빌드 방법](commands.md#소스에서-빌드하기)

## 한 줄 설치

패키지 등록 뒤에는 [uv](https://docs.astral.sh/uv/)가 있으면 `uv tool install yhfolio`, Rust가 있으면 `cargo install yhfolio --locked` 중 하나를 쓰세요. 아직 해당 저장소에 없다면 위 압축 파일을 쓰거나, 소스 폴더에서 `cargo install --path . --locked`를 실행하세요. 설치 뒤 새 터미널에서 `yhfolio --version`으로 확인합니다.

## 메뉴로 돌아가기

[첫 거래 기록하기](../../README.ko.md#처음-써-보기)

**잘못 입력했다면** 2번에서 해당 내역의 번호를 고르세요. 목록 아래에 `+`가 보이면 `+`를 입력해 이전 내역도 볼 수 있습니다. 날짜, 수량, 단가를 고치거나 해당 내역을 삭제할 수 있습니다. 종목이나 매수·매도를 잘못 골랐다면 그 건을 삭제한 뒤 다시 기록하세요. 마지막 작업 전체를 한꺼번에 되돌릴 수는 없습니다.

**증권사와 대조하려면** **3번**을 선택하고 증권사의 보유 수량을 입력하세요. 현금은 야후에 잔액이 있을 때만 묻습니다. 현금도 관리하려면 **6. 입출금 기록하기**에서 실제 입출금 내역을 먼저 기록하세요. **4. 보유 종목 보기**에서는 전량 매도한 종목과 목록에만 있는 종목도 볼 수 있습니다. [CSV 대조와 배당세 설정](commands.md#증권사와-대조하기)

## 파일로 한꺼번에 넣기

`yhfolio template trades.csv`를 실행하면 한글 Excel에서도 열 수 있는 빈 CSV 양식이 생깁니다. 기존 파일은 덮어쓰지 않습니다. 체결 내역을 채워 CSV로 저장한 뒤 `yhfolio add trades.csv --portfolio 1`로 미리 보세요. `1`은 내 포트폴리오 번호나 이름으로 바꿉니다. [CSV와 JSON 안내](commands.md#csv-가져오기)에서 한글 열 이름이나 현금 내역을 다루는 방법을 볼 수 있습니다. 읽을 수 없는 줄이 하나라도 있으면 줄 번호를 알려 주고 아무것도 넣지 않습니다.

## 저장하기 전에

- 파일이나 한 줄 명령으로 거래를 넣을 때는 `--apply`가 없으면 미리보기만 합니다. 질문에 답하며 입력할 때는 저장할지 먼저 묻습니다. 미리보기에서는 야후의 현재 내역만 읽습니다.
- 한국 주식은 여섯 자리 코드나 영문 회사명으로 찾아보세요. 후보가 하나라도 직접 골라야 합니다. 예: `005930.KS`, `247540.KQ`. 단가는 상장 통화로 입력하세요. 현금 자동 계산을 켜면 야후가 잔액을 계산할 때 환산합니다.
- 미래 날짜는 저장할 수 없습니다. 야후에 없는 종목은 코드를 다시 입력하세요. 상장폐지된 종목이 맞다면 다음 종목 코드 질문에 `/keep`을 입력하세요. 조회 자체가 안 되면 저장 전에 종목 코드와 가격 단위를 직접 확인하세요.
- 야후에 같은 거래나 입출금 내역이 있으면 메뉴에서 하나 더 기록할지 묻습니다. Enter를 누르면 건너뜁니다. 한 줄 명령으로 한 건 더 기록하려면 `--again`을 붙이세요. 파일에 똑같은 체결이 두 건이고 야후에는 한 건만 있다면 한 건을 더 넣습니다.
- 미리보기에는 현재 잔액만 나옵니다. 현금 자동 계산을 켜면 매매와 배당도 잔액에 반영됩니다. 끄면 입출금 등 현금 내역만 반영됩니다.
- 저장 도중 멈추거나 Ctrl-C로 중단했다면 전송 건수와 저장을 확인한 건수가 다를 수 있습니다. 야후에서 내역을 먼저 확인하세요. 저장됐는지 확인이 안 돼도 프로그램이 같은 거래를 다시 보내지는 않습니다. 같은 파일을 다시 입력하면 이미 저장된 건은 건너뜁니다.
- 야후 요청은 한 번에 하나씩 보냅니다. 야후가 요청을 거부하면 화면에 표시된 시간까지 기다리세요.

## 로그인과 다른 사용 방법

[로그인 정보 지우기](#로그인-정보-지우기)

`yhfolio login`을 실행하면 설치된 Chrome, Edge 또는 Chromium으로 로그인 창을 엽니다. 평소 쓰는 브라우저와는 별도로 로그인 상태를 보관합니다. 로그인이 만료됐으면 `yhfolio login --fresh`를 실행하세요. 윈도우에서 명령을 중간에 끊었다면 로그인 창을 직접 닫아 주세요.

창에서 로그인할 수 없다면 본인 브라우저에서 쿠키를 Netscape 또는 JSON 형식으로 내보내고 `yhfolio login --with file --file cookies.txt`로 불러오세요. 이미 [OpenCLI](https://github.com/jackwener/opencli)에 연결된 Chrome 프로필이 있다면 `login --with opencli`와 `--profile`에 프로필 별칭을 적는 방법도 있습니다.

메뉴와 질문에 쓸 언어는 `YHFOLIO_LANG`, `LC_ALL`, `LC_MESSAGES`, `LANG`, 시스템 화면 언어 순으로 정합니다. 먼저 설정된 값을 쓰며 한국어가 아니면 영어로 나옵니다. macOS에서는 `YHFOLIO_LANG=ko yhfolio`로 한 번만 바꿀 수 있습니다. 윈도우 PowerShell에서는 `$env:YHFOLIO_LANG = 'ko'`를 실행하면 지금 열려 있는 창에 적용됩니다. 영어로 바꾸려면 `en`을 쓰세요. 명령 이름과 옵션, JSON 출력은 그대로입니다. 한국어가 깨지면 터미널이나 PowerShell 콘솔에서 직접 실행하세요. 파일이나 파이프로 전달한 출력은 UTF-8입니다.

**체결 화면이나 받은 문자가 있다면:** 이미 AI 도구를 쓰는 경우에만 [AGENTS.md](../../AGENTS.md)를 참고하세요. AI가 화면이나 텍스트를 읽고 거래 파일을 만들 수 있습니다. 파일을 미리 본 뒤 내가 동의한 건만 넣으세요. yhfolio만 써도 되며, 도구 자체는 이미지나 AI를 사용하지 않습니다.
