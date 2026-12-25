# PROJECT

DSX의 로드맵이다. 앞으로 할 일과 아직 정하지 않은 것만 적는다.

- 왜 이렇게 만드는지와 결정: [docs/INTENT.md](docs/INTENT.md)
- 무엇을 약속하는지(요구사항과 수용 기준): [docs/SPEC.md](docs/SPEC.md)
- 조사와 측정: [docs/RESEARCH.md](docs/RESEARCH.md)
- 코어와 서브시스템의 모양: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)

## 이 문서를 고치는 때

1. 릴리스할 때마다 고친다. 그 릴리스로 끝난 항목은 지우고 CHANGELOG에 남긴다.
2. 소유자가 답한 질문은 지우고, 답은 INTENT와 SPEC에 결정으로 적는다.
3. 새로 미루는 일이나 새로 생긴 질문은 생긴 그 변경에서 여기에 더한다. 다른 문서에는 이 문서의 항목을 가리키기만 한다.

## 구현 방향

새 구조는 아래 순서로 만든다. 각 단계는 "넘어가는 조건"을 보인 뒤에 다음 단계로 간다.

### 왜 재는 것부터 하는가

가장 큰 위험은 Windows `arch/`의 메모리 관리가 진짜 커널의 기대를 정확히, 빠르게 따르느냐다. 여기서 막히면 구조 전체가 막히므로 이것부터 시험한다(RESEARCH R20).

이 구조에서는 앱의 시스템 콜 하나가 격리 칸을 나갔다 오는 일(VM exit) 한 번이 된다. 2026-12-06에 이 비용이 성패를 가른다고 봤고, 아직 재지 않았다(RESEARCH R7, R28). 첫 시험은 **WHP exit 왕복 시간과, FLO를 쓸 때 Android의 초당 시스템 콜 수**를 재는 것이다.

### 단계

| 단계 | 할 일 | 넘어가는 조건 | 근거 |
|---|---|---|---|
| 0 | **기준선 재기.** 세 값은 Windows `arch/`를 만들기 전에 지금 DSA에서 먼저 잴 수 있다. 쉬는 Android가 건드리는 메모리, 초당 시스템 콜 수, CTS 기준 통과율이다. 여기에 WHP exit 왕복 시간을 더한다 | 네 값이 잰 환경(빌드, 기계)과 함께 RESEARCH에 있다. WHP exit 왕복과 초당 시스템 콜 수로 계산한 전환 비용이 RESEARCH에 있다 | INTENT D1, D4, RESEARCH R14, R26, R28 |
| 1 | **코어를 `dsx/`로.** DSA 안에서 게스트 중립 코드(합성기, 창 규칙, 전원, 메모리, 디스크, 업데이트)를 떼어 내 DSA의 `dsx/`로 옮긴다. 새로 따로 쓰지 않는다. Core sync가 그것을 DSX로 가져온다. `session.rs`가 Android 프로토콜에 묶여 있는 것이 걸림돌이다 | 두 저장소 `develop`의 `dsx/`가 같고(X-FR-19), 옮긴 뒤에도 DSA의 Windows 동작이 전과 같다는 시험이 있다 | INTENT D16, ARCHITECTURE §5 |
| 2 | **커널 `arch/`.** 커널 소스에서 `arch/` 하나만 새로 만들고 나머지(VFS, binder, SELinux, 네트워크, 스케줄러, 메모리 관리)는 진짜를 그대로 쓴다. 커널은 여러 CPU에서 동시에 돈다(SMP) | 커널이 VM 없이 호스트 프로세스 하나로 `/init`까지 가고, 변경이 `arch/` 아래에만 있다(X-FR-1, X-FR-15) | INTENT D1 |
| 3 | **격리 칸과 시스템 콜 전달.** 게스트 프로세스마다 호스트 프로세스 하나와 격리 칸 하나(Windows는 WHP, macOS는 Hypervisor.framework). `syscall` 명령이 그대로 걸려 커널 프로세스로 간다 | 앱 바이너리를 고치지 않고 시스템 콜이 커널 프로세스에서 처리되고, 칸 안의 코드가 붙여 준 메모리 밖을 못 읽는다(X-FR-2). 단계 0의 WHP exit 값을 이 구현에서 다시 잰다 | INTENT D2, D6 |
| 4 | **fork.** 진짜 커널이 COW를 결정하고, `arch/`는 공유 메모리 구역을 두 격리 칸에 읽기 전용으로 붙였다가 쓰기가 일어난 페이지만 나눈다 | 위험과 첫 시험 1: zygote의 fork에서 격리 칸에 메모리를 붙이고 떼는 비용과 COW 정확성(X-FR-3) | INTENT D2, RESEARCH R5 |
| 5 | **binder와 커널의 나머지 정확성.** | 위험과 첫 시험 2~4: binder의 메모리 매핑, 시그널·`futex`·`ptrace`, 커널 파일 시스템이 호스트 캐시를 쓸 때 `/data`의 쓰기와 일관성(X-FR-6) | INTENT D1, D4 |
| 6 | **서비스.** 켜고 끄는 관리는 게스트의 `init`이 계속 맡는다(DSL은 systemd가 앱을 여는 데 필요한 최소 대상만 올린다). 게스트의 프로세스 상태를 호스트의 우선순위와 메모리 우선순위로 잇는다 | 게스트 서비스가 각각 호스트 프로세스로 보이고(X-FR-2), 우선순위가 이어진다(X-FR-17) | INTENT D4, D11 |
| 7 | **HAL과 장치.** 게스트의 드라이버나 HAL 자리에 DSX 것을 두고, 커널 프로세스가 호스트 API를 다른 호스트 프로그램처럼 부른다(`dsx/hal/`). Linux 커널 호스트는 통과 | X-FR-7, X-FR-8의 수용 기준. Linux 호스트에서는 X-FR-4, X-FR-16 | INTENT D3, D5 |
| 8 | **창.** 게스트 창마다 호스트 창 하나(`dsx/window/`) | X-FR-9, X-FR-10의 수용 기준을 실제 하드웨어에서 손으로 확인한다(SPEC §6) | INTENT D7 |
| 9 | **메모리 확인.** 위험과 첫 시험 5: 앱이 없을 때와 FLO를 띄웠을 때의 실제 RAM | X-NFR-5를 잰 값으로 보인다. 단계 0의 기준선과 같은 방법으로 잰다 | INTENT D1, D4 |
| 10 | **게스트.** 단계 2~9의 커널 프로세스와 격리 칸 위에 DSL을 먼저 만들고 그다음 DSW를 만든다 | L-*, W-*의 수용 기준 | INTENT D11, D12, D13, D15 |
| 11 | **DSG.** DSX의 게스트 가운데 DSG가 가장 나중이다 | G-*의 수용 기준 | INTENT D14, D15 |

### DSL 작업 (2026-12-25 기준)

코어의 상태는 DSA 저장소의 `PROJECT.md`가 적는다. 여기에는 DSL만의 작업을 적는다. "진행 중"인 것은 병합 전이고 실제 부팅에서 확인하지 않았다.

| 작업 | 상태 | 앞서야 하는 것 |
|---|---|---|
| Ubuntu Server 부팅(L-FR-2, L-FR-3) | Windows와 Linux의 x86_64에서 된다. CI가 Ubuntu Server 24.04를 부팅하고 셸에서 명령을 돌린다(PR 328). arm64와 macOS에서는 아직 부팅해 보지 않았다. 네트워크를 쓰는 중에 커널 프로세스가 끝나던 결함(실행 51519696332, Windows와 Linux에 한 번씩)은 고쳤다(Windows는 PR 351, Linux는 PR 352). 소유자의 PC(Windows 11)에 2026-12-24에 설치해 부팅했고 켜 두었다 | |
| `apt`와 네트워크(L-FR-3, X-FR-7) | 코드가 들어갔다(PR 346). CI의 Windows와 Linux에서 패키지를 설치하고 그 서비스를 돌렸다(실행 51514543293). 배포판의 서버에 호스트의 `localhost`로 접속하는 것은 PR 357에 있고 시험을 통과했다. X-FR-7에 넣을 문장을 소유자가 정하면 병합한다 | 부팅 |
| 켜고 끄기, 설치와 제거 | 코드가 들어갔다(PR 344). 소유자의 PC에 `dsl` 명령으로 설치하고 켰다(2026-12-24). 설치 프로그램은 아직 없다 | 부팅 |
| 앱마다 자기 이름의 프로그램 | core의 코드(`dsx/process/named.rs`)는 DSA의 합본과 함께 들어온다. DSL의 앱에 잇는 일은 아직 없다 | 합본 병합 |
| Microsoft Store 배포(MSIX) | 시작하지 않았다(INTENT D23) | 설치 프로그램, 앱마다의 프로그램 |
| 시작 메뉴, 소리, 폴더와 드라이브, `\\dsx`(L-FR-5, X-FR-21, X-FR-22) | 코드가 들어갔다(PR 344, 345). 실제 PC에서는 확인하지 않았다 | 부팅 |
| 앱 창, 입력, IME, 클립보드(L-FR-4, L-FR-5, X-FR-9) | Linux 호스트는 코드가 들어갔다(PR 347). 실제 데스크톱에서는 확인하지 않았다. Windows와 macOS의 창은 아직 없다. 공유 메모리에 그리는 앱의 창을 먼저 만든다 | 부팅 |
| Windows와 macOS에서 GPU로 그리는 앱 | 시작 전. 렌더러 프로세스와 그 클라이언트가 DSA 저장소에만 있어 `dsx/`로 옮겨야 하고, 배포판에 넣을 게스트 Vulkan 드라이버가 필요하다. Linux 호스트는 호스트의 렌더 노드를 직접 쓴다(X-FR-16) | DSA의 B8(VM 코드 삭제). 같은 코드를 고치는 중이다 |
| CUDA | 코드가 들어갔다(PR 348). NVIDIA GPU가 있는 PC에서 확인하지 않았다 | 부팅 |
| `dsl shell`과 터미널 등록(L-FR-6) | `dsl shell`은 된다(PR 328). root로 열고, 호스트의 현재 폴더나 `--cd`가 적은 폴더에서 시작한다(PR 356). 터미널 프로필 등록이 남았다 | 현재 폴더는 폴더와 드라이브 |
| `rseq` 시스템 콜 | 시작 전. WSL2의 커널에는 있고(`CONFIG_RSEQ=y`) DSL의 커널은 없다고 답한다. glibc는 `getcpu`로 넘어가 답은 맞지만, `tcmalloc`처럼 이것으로 CPU별 캐시를 만드는 프로그램은 느린 길로 간다(얼마나 느린지는 재지 않았다). Android의 앱은 쓰지 않는다 | 부팅, `apt`와 네트워크 |
| 설정 앱(X-FR-20) | 첫 판을 만드는 중이다(2026-12-25). 운영체제 목록, 폴더 공유, `localhost` 포트(L-FR-20)부터 넣는다. WinFsp 저작권 표시(X-FR-22)를 여기에도 넣는다 | |

### DSW와 DSG 작업 (2026-12-26 기준)

기다리지 않아도 되는 부분을 먼저 시작했다(INTENT D15). 모두 병합 전이다.

| 작업 | 내용 | 상태 | 요구사항 |
|---|---|---|---|
| DSG 커널 | 공개된 XNU에서 기계에 닿는 층만 바꾸어 호스트 프로그램으로 켠다. 첫 목표는 버전 한 줄을 출력하는 것이다 | 진행 중 | G-FR-1, G-FR-6, G-FR-7 |
| DSW 커널 | 커널이 격리 칸 안에서도 도는 구조(D22)에서 `ntoskrnl.exe`의 무엇을 아직 고쳐야 하는지 가리고, 고칠 곳의 목록을 만들고 적용하는 도구를 쓴다 | 진행 중. 될지는 아직 모른다 | W-FR-1, W-FR-2, W-FR-3 |
| DSW 샌드박스 | Windows 호스트에서 앱을 AppContainer와 작업 개체 안에서 돌린다. 게스트 커널이 필요 없다 | 진행 중 | W-FR-11, W-FR-12 |

### 먼저 잴 것과 남은 측정

| 항목 | 내용 | 근거 |
|---|---|---|
| 시스템 콜 비용 | WHP exit 왕복 시간과, 앱을 쓸 때의 초당 시스템 콜 수 | RESEARCH R7, R28 |
| 쉬는 게스트가 건드리는 메모리 | 쉬는 Android가 실제로 건드리는 메모리 양. 가장 불확실한 값이다 | RESEARCH R10, R26 |
| 호환성 | Android 호환성 시험(CTS)을 지금 DSA와 새 구조에서 둘 다 돌려 통과율을 비교한다 | INTENT D1 |
| 커널 프로세스의 실제 크기 | 지금 VM 커널은 회수 불가 slab 77, 페이지 표 28, vmalloc 41 MiB. 호스트가 건드리지 않은 페이지를 내보내는 속도, 앱이 떠 있을 때의 값 | RESEARCH R10, R26 |
| 통과 목록 | Linux 커널 호스트에서 통과시킬 호출의 목록은 측정으로 정한다 | INTENT D3 |
| 커널 주소 상수 | `ntoskrnl.exe`의 높은 주소 상수 4,768곳을 종류별로 나누기 | RESEARCH R6 |

### 시스템 콜 비용을 줄일 후보

줄일 방법의 후보(모두 미확인): 커널 없이 처리할 수 있는 가벼운 호출(`clock_gettime` 같은 vDSO)은 격리 칸 안에서 끝내고, binder처럼 자주 도는 경로는 한 번의 exit에 여러 일을 묶는다.

## 조사 과제

### 서브시스템별 iOS 호스트 가능성

DSA는 iOS 호스트를 정했다. WKWebView의 WebContent 프로세스는 JIT을 쓸 수 있고 앱 프로세스는 쓸 수 없으므로, 네이티브 iOS 앱 안에서 WebAssembly 호스트를 만든다. wasm은 게스트 프로세스마다의 격리 칸으로만 쓰고, 커널은 같은 WebContent 안에서 wasm으로 빌드해 복사 없이 돌린다. 그래픽은 네이티브(gfxstream과 MoltenVK)다. 사이드로딩 빌드와 원격 형태는 없다. 근거와 조사는 DSA 저장소 `develop`의 문서에 있다(DSA 문서는 `develop`에만 있다): [R146](https://github.com/thisisthepy/desktop-subsystem-for-android/blob/develop/docs/RESEARCH.md), [R147](https://github.com/thisisthepy/desktop-subsystem-for-android/blob/develop/docs/RESEARCH.md), [D40](https://github.com/thisisthepy/desktop-subsystem-for-android/blob/develop/docs/INTENT.md).

DSX의 각 서브시스템이 같은 구조로 iOS에서 돌 수 있는지 알아낸다. 결과는 RESEARCH에 적고, 서브시스템마다 가능, 조건부, 불가능 가운데 하나로 정한다.

| 대상 | 알아낼 것 |
|---|---|
| DSL | 진짜 Linux 커널을 소스에서 wasm으로 빌드할 수 있는가. 새 `arch/`를 DSA와 같은 것으로 쓸 수 있는가. 배포판 사용자 공간(systemd 최소 대상 포함)이 wasm 격리 칸에서 그대로 도는가 |
| DSG | 진짜 XNU를 소스에서 wasm으로 빌드할 수 있는가. XNU가 가정하는 CPU 기능, Mach 메모리 관리, 커널 확장 경계가 wasm에서 성립하는가. DSX가 직접 만드는 프레임워크를 wasm 격리 칸이나 네이티브 쪽 어디에 둘 수 있는가 |
| DSW | `ntoskrnl.exe`는 소스 없이 바이너리를 바이너리 수준에서 패치해 쓴다. 이 커널과 모든 Windows 바이너리를 wasm으로 바이너리 번역해야 하므로 불가능할 수 있다. 번역이 가능한지, 가능하다면 성능과 정확성이 어떤지, 불가능하다면 어떤 부분에서 막히는지 |
| 모두의 한계 | 게스트가 실행 중에 만드는 코드(JIT, 동적 코드 생성)를 wasm에서 어떻게 받는가. wasm32의 4 GiB 메모리 한도와 WebContent의 jetsam(메모리 초과 종료) 아래에서 서브시스템별로 몇 개의 프로세스가 들어가는가. 앱이 화면 밖으로 나가면 멈추는 문제를 서브시스템별로 어떻게 다루는가 |

## 열린 질문

| ID | 질문 |
|---|---|
| Q3 | 코드 서명: 인증서는 SignPath Foundation(오픈 소스에 무료)으로 정했고 아직 신청하지 않았다. 우리 프로그램에 링크한 라이브러리와, 우리 프로그램이 올리는 커널 파일은 따로 서명할 Windows 파일이 아니다(DSA 저장소의 RESEARCH R74) |

## 다시 확인할 것

설계 논의에서 기억에 기대어 적은 내용이다. 구현 전에 문서로 확인한다.

- Win32 API에는 fork가 없지만 NT 커널에는 있다. WSL1의 `lxcore.sys`는 NT 메모리 관리자에게 주소 공간을 copy-on-write로 복제하게 해서 fork를 처리했다. 사용자 모드에서도 `RtlCloneUserProcess`, `NtCreateProcessEx`로 부를 수 있다(RESEARCH R5).
- Windows Terminal 프래그먼트의 경로: 설치 프로그램이 모든 사용자용은 `%ProgramData%\Microsoft\Windows Terminal\Fragments\DSA`, 사용자별은 `%LOCALAPPDATA%\Microsoft\Windows Terminal\Fragments\DSA`에 JSON 파일을 둔다(SPEC L-FR-6).
