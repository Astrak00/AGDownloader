package courses

import (
	"slices"
	"testing"

	"github.com/Astrak00/AGDownloader/types"
)

func TestMatchCourses(t *testing.T) {
	courses := types.Courses{
		{Name: "Inteligencia Artificial", ID: "1"},
		{Name: "Redes de Computadores", ID: "2"},
		{Name: "Redes", ID: "3"},
		{Name: "Sistemas Distribuidos", ID: "4"},
	}
	tests := map[string]struct {
		searches []string
		want     []string
	}{
		"all":                       {[]string{"all"}, []string{"1", "2", "3", "4"}},
		"exact name":                {[]string{"Redes"}, []string{"3"}},
		"partial name":              {[]string{"redes de"}, []string{"2"}},
		"id":                        {[]string{"4"}, []string{"4"}},
		"words and id":              {[]string{"inteligencia Distribuidos 3"}, []string{"1", "3", "4"}},
		"several values":            {[]string{"4", " 1"}, []string{"1", "4"}},
		"short words don't match":   {[]string{"Teoría de Juegos"}, nil},
		"no duplicates":             {[]string{"Sistemas", "Distribuidos"}, []string{"4"}},
		"empty value is not a name": {[]string{""}, nil},
	}
	for name, tt := range tests {
		t.Run(name, func(t *testing.T) {
			var got []string
			for _, course := range matchCourses(tt.searches, courses) {
				got = append(got, course.ID)
			}
			if !slices.Equal(got, tt.want) {
				t.Errorf("matched %v, want %v", got, tt.want)
			}
		})
	}
}

func TestPrepareCoursesSortsAndDistinguishesRepeatedNames(t *testing.T) {
	got := prepareCourses(types.Courses{{Name: "Redes", ID: "2"}, {Name: "Cálculo", ID: "3"}, {Name: "Redes", ID: "1"}}).GetCoursesName()
	want := []string{"Cálculo", "Redes (1)", "Redes (2)"}
	if !slices.Equal(got, want) {
		t.Errorf("names = %v, want %v", got, want)
	}
}
