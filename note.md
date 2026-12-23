# main is green again on attnx's contract test

`TestEveryHarnessAnswersTheContractWithItsFake/attnx/chat` failed on every run since `3b0023e310`. That change gave the attnx adapter a download, so its facts name the program in it (`Executable.Own`), and the test still wanted none. The test now wants `"attnx"`. No product code changes.
