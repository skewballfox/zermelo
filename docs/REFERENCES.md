# References

Some of zermelo's checks and measurements use ideas from published research. This page gives credit to the authors. It also tells you where zermelo is different, so do not assume that the results of a paper apply to zermelo.

## Functions that tests run but do not check

Used by `pseudo-tested-function`.

- Rainer Niedermayr, Elmar Juergens, Stefan Wagner. "Will My Tests Tell Me If I Break This Code?" CSED 2016. [arXiv:1611.07163](https://arxiv.org/abs/1611.07163), [doi:10.1145/2896941.2896944](https://doi.org/10.1145/2896941.2896944)
- Oscar Luis Vera-Pérez, Benjamin Danglot, Martin Monperrus, Benoit Baudry. "A Comprehensive Study of Pseudo-tested Methods." Empirical Software Engineering, 2018. [arXiv:1807.05030](https://arxiv.org/abs/1807.05030), [doi:10.1007/s10664-018-9653-2](https://doi.org/10.1007/s10664-018-9653-2)

**What zermelo uses:** the term *pseudo-tested*, and the method: replace the whole body of a function, and see if a test fails.

**What is different:** the papers study Java methods. zermelo uses trivial values for Rust types.

## Oracle gap

Used by the oracle gap list at `--level deep`.

- Kush Jain, Goutamkumar Tulajappa Kalburgi, Claire Le Goues, Alex Groce. "Mind the Gap: The Difference Between Coverage and Mutation Score Can Guide Testing Efforts." 2023. [arXiv:2309.02395](https://arxiv.org/abs/2309.02395)

**What zermelo uses:** the term *oracle gap*, and the measurement: coverage minus mutation score.

**What is different:** zermelo counts coverage regions. Its mutants only replace whole function bodies.

## Tests that repeat other tests

Related to `coverage-subsumed`, `mutation-subsumed` and `kills-no-mutant`.

- M. Jean Harrold, Rajiv Gupta, Mary Lou Soffa. "A Methodology for Controlling the Size of a Test Suite." ACM Transactions on Software Engineering and Methodology, 1993. [doi:10.1145/152388.152391](https://doi.org/10.1145/152388.152391)
- Negar Koochakzadeh, Vahid Garousi. "A Tester-Assisted Methodology for Test Redundancy Detection." Advances in Software Engineering, 2010. [doi:10.1155/2010/932686](https://doi.org/10.1155/2010/932686)
- August Shi, Alex Gyori, Milos Gligoric, Andrey Zaytsev, Darko Marinov. "Balancing Trade-Offs in Test-Suite Reduction." FSE 2014. [doi:10.1145/2635868.2635921](https://doi.org/10.1145/2635868.2635921)

**What is related:** this research removes a test if other tests meet the same requirements. A requirement can be a covered part of the code, or a mutant that a test kills (Shi et al.). Koochakzadeh and Garousi report that coverage alone can give many false positives. For this reason, `coverage-subsumed` is a heuristic.

**What is different:** zermelo compares a test with one other test, not with all other tests together. It reports tests and never removes them.

## Checked coverage

zermelo does not use this yet. [LIMITATIONS.md](LIMITATIONS.md) names it as a possible improvement of `coverage-subsumed`.

- David Schuler, Andreas Zeller. "Assessing Oracle Quality with Checked Coverage." ICST 2011. [doi:10.1109/ICST.2011.32](https://doi.org/10.1109/ICST.2011.32)
